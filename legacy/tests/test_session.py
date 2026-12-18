# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Session: copies to Picks/Rejects, undo, resume, ratings/labels as XMP, and the input folder is never touched."""
import os

import pytest
from conftest import read, snapshot, write


@pytest.fixture
def mods(qapp):
    from imai.session import PICK, REJECT, Session
    from imai.ui_common import scan_folder
    return Session, PICK, REJECT, scan_folder


def test_decisions_copy_undo_resume(tmp_path, mods):
    Session, PICK, REJECT, scan_folder = mods
    inp, out = str(tmp_path / "in"), str(tmp_path / "out")
    for i in range(5):
        write(os.path.join(inp, f"DSC_{i:04d}.NEF"), os.urandom(1000 + i))
        write(os.path.join(inp, f"DSC_{i:04d}.JPG"), b"j")
    write(os.path.join(inp, "DSC_0001.xmp"), "x")
    write(os.path.join(inp, "DSC_0002.NEF.xmp"), "y")
    before = snapshot(inp)

    files, side = scan_folder(inp, False)
    assert [os.path.basename(f) for f in files] == [f"DSC_{i:04d}.NEF" for i in range(5)]   # JPEGs ignored
    assert len(side) == 2

    with pytest.raises(ValueError):
        Session(inp, os.path.join(inp, "sub"))          # output inside input is refused

    s = Session(inp, out)

    def rel(p):
        return os.path.relpath(p, inp)

    s.set_state(rel(files[0]), files[0], side.get(files[0], ()), PICK)
    s.set_state(rel(files[1]), files[1], side.get(files[1], ()), PICK)
    s.set_state(rel(files[2]), files[2], side.get(files[2], ()), REJECT)
    s.set_state(rel(files[1]), files[1], side.get(files[1], ()), REJECT)     # change of mind
    s.set_state(rel(files[3]), files[3], (), PICK)
    s.undo()                                                                   # undo the pick of #3
    s.close()

    assert sorted(os.listdir(os.path.join(out, "Picks"))) == ["DSC_0000.NEF"]
    assert sorted(os.listdir(os.path.join(out, "Rejects"))) == [
        "DSC_0001.NEF", "DSC_0001.xmp", "DSC_0002.NEF", "DSC_0002.NEF.xmp"]
    assert read(os.path.join(out, "Rejects", "DSC_0001.NEF")) == read(files[1])
    assert snapshot(inp) == before, "input folder changed"

    s2 = Session(inp, out)                                                     # resume
    assert s2.counts() == (1, 2)
    s2.close()


def test_ratings_labels_batch_undo(tmp_path, mods):
    Session, PICK, REJECT, _scan = mods
    inp, out = str(tmp_path / "in"), str(tmp_path / "out")
    fs = []
    for i in range(4):
        p = os.path.join(inp, f"Z_{i}.NEF")
        write(p, os.urandom(500))
        fs.append(p)
    write(os.path.join(inp, "Z_0.xmp"),
          '<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="r"><rdf:Description rdf:about="" '
          'xmlns:dc="d" xmp:Rating="1"/></rdf:RDF></x:xmpmeta>')
    before = snapshot(inp)
    name = os.path.basename

    s = Session(inp, out)
    s.set_rating(name(fs[0]), 4)                          # rating before deciding
    s.set_state(name(fs[0]), fs[0], [os.path.join(inp, "Z_0.xmp")], PICK)
    s.set_label(name(fs[0]), "Red")
    b = s.new_batch()
    s.set_state(name(fs[1]), fs[1], (), PICK, batch=b)
    s.set_state(name(fs[2]), fs[2], (), REJECT, batch=b)
    s.set_state(name(fs[3]), fs[3], (), REJECT, batch=b)
    s.set_rating(name(fs[2]), 2)
    first = s.undo()                                      # one undo reverts the whole batch
    s.close()

    x = read(os.path.join(out, "Picks", "Z_0.xmp"), "r")
    assert 'xmp:Rating="4"' in x and 'xmp:Label="Red"' in x and "xmlns:xmp=" in x and 'xmlns:dc="d"' in x
    assert sorted(os.listdir(os.path.join(out, "Picks"))) == ["Z_0.NEF", "Z_0.xmp"]
    assert os.listdir(os.path.join(out, "Rejects")) == []
    assert first == "Z_1.NEF" and s.states == {"Z_0.NEF": "pick"}
    assert snapshot(inp) == before

    s2 = Session(inp, out)
    assert s2.ratings == {"Z_0.NEF": 4, "Z_2.NEF": 2} and s2.labels == {"Z_0.NEF": "Red"}
    s2.close()


def test_copy_worker_refuses_paths_outside_output(tmp_path, qapp):
    from imai.session import CopyWorker
    out, inp = str(tmp_path / "out"), str(tmp_path / "in")
    w = CopyWorker(out, inp)
    with pytest.raises(PermissionError):
        w._guard(os.path.join(inp, "x.NEF"))
    with pytest.raises(PermissionError):
        w._guard(str(tmp_path / "elsewhere" / "x.NEF"))
    w._guard(os.path.join(out, "Picks", "x.NEF"))          # allowed
