# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Shared pytest fixtures. Tests that touch Qt classes ask for `qapp`; they are skipped where PySide6 is missing."""
import hashlib
import os
import sys

import pytest

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)


@pytest.fixture(scope="session")
def qapp():
    qtcore = pytest.importorskip("PySide6.QtCore")
    app = qtcore.QCoreApplication.instance() or qtcore.QCoreApplication([])
    yield app


def snapshot(folder):
    """Size, mtime and hash of every file under `folder`: used to prove the input is never written to."""
    out = {}
    for root, _dirs, files in os.walk(folder):
        for name in files:
            p = os.path.join(root, name)
            st = os.stat(p)
            with open(p, "rb") as f:
                out[p] = (st.st_size, st.st_mtime, hashlib.sha256(f.read()).hexdigest())
    return out


def write(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb" if isinstance(data, bytes) else "w") as f:
        f.write(data)


def read(path, mode="rb"):
    with open(path, mode) as f:
        return f.read()
