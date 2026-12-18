# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""The accuracy-test tool: folder matching, scoring and the report, with a fake engine."""
import json
import os
import sys

import numpy as np
from conftest import read, snapshot, write
from test_birdid import SPECIES, engine, fake_detector, letterboxed, photo

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "tools"))
import accuracy_test as at  # noqa: E402

from imai.birdid.taxonomy import Taxonomy  # noqa: E402


def test_collect_scores_and_reports(tmp_path):
    photos, out = str(tmp_path / "photos"), str(tmp_path / "report")
    for folder, names in {"Red Bird": ["r1.NEF", "r2.NEF", "skip.JPG"], "blue bird": ["b1.NEF"],
                          "Unknown": ["u1.NEF"], "No bird": ["n1.NEF"], "Dodo": ["d1.NEF"]}.items():
        for n in names:
            write(os.path.join(photos, folder, n), b"x")
    before = snapshot(photos)

    items, notes = at.collect(photos, Taxonomy(SPECIES))
    kinds = {os.path.basename(i.path): i.kind for i in items}
    assert kinds == {"r1.NEF": "species", "r2.NEF": "species", "b1.NEF": "species", "u1.NEF": "unknown",
                     "n1.NEF": "no bird", "d1.NEF": "unmatched"}
    assert notes["blue bird"] == "Blue Bird" and "NOT FOUND" in notes["Dodo"]

    colours = {"r1.NEF": (230, 10, 10), "r2.NEF": (10, 10, 230), "b1.NEF": (10, 10, 230), "u1.NEF": (10, 230, 10)}

    def load(path):
        name = os.path.basename(path)
        if name == "d1.NEF":
            raise ValueError("unreadable")
        return photo(colour=colours.get(name, (128, 128, 128))), None, None

    def detector_for_bird_photos(x):
        # "no bird" frame is plain grey: return nothing for it
        if abs(float(x.mean()) - 128 / 255) < 0.02:
            return {"output0": np.zeros((1, 1, 6), dtype=np.float32)}
        return fake_detector(letterboxed((150, 100, 250, 200), 400, 300))(x)

    rows = at.evaluate(engine(detector_for_bird_photos), items, load)
    s = at.summarise(rows)
    assert s["top1"] == "67% (2/3)" and s["errors"] == 1 and s["no_bird_recognised"] == "100% (1/1)"
    assert s["per_species_top1"] == {"Red Bird": "1/2", "blue bird": "1/1"}
    at.write_report(out, rows, s, notes, {"pack": "test"})
    assert sorted(os.listdir(out)) == ["report.md", "results.csv", "summary.json"]
    report = read(os.path.join(out, "report.md"), "r")
    assert "First guess right | 67% (2/3)" in report and "r2.NEF (Red Bird): Blue Bird" in report
    assert json.loads(read(os.path.join(out, "summary.json"), "r"))["summary"]["photos"] == 6
    assert snapshot(photos) == before


def test_out_inside_photos_is_refused(tmp_path):
    assert at._inside(str(tmp_path / "p" / "r"), str(tmp_path / "p"))
    assert not at._inside(str(tmp_path / "r"), str(tmp_path / "p"))


def test_place_prior_is_used_and_world_kept(tmp_path):
    from imai.birdid import lists
    photos = str(tmp_path / "photos")
    write(os.path.join(photos, "Green Bird", "g1.NEF"), b"x")
    items, _ = at.collect(photos, Taxonomy(SPECIES))

    def load(path):
        return photo(colour=(150, 150, 20)), None, (10.0, 77.0)           # red-or-green bird, with GPS

    seen = []

    def prior_for(gps):
        seen.append(gps)
        return lists.place_prior(4, lists.SpeciesList("Greens", frozenset({1}), "nearby")), "Greens"

    rows = at.evaluate(engine(fake_detector(letterboxed((150, 100, 250, 200), 400, 300))), items, load,
                       prior_for=prior_for)
    assert seen == [(10.0, 77.0)] and rows[0].place_list == "Greens"
    assert rows[0].guesses[0][1] == "Green Bird" and rows[0].world
    s = at.summarise(rows)
    assert s["top1"] == "100% (1/1)" and "without_place" in s and s["place_lists"] == {"Greens": 1}
