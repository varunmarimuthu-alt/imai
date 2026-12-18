# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
import os
import sys
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from imai.assist import BLURRY, KEEPER, first_pass, last_pass


def test_assist():
    groups = [["a1", "a2", "a3", "a4"], ["s1"], ["s2"], ["b1", "b2"]]
    sharp = {"a1": 100, "a2": 300, "a3": 120, "a4": 290, "s1": 250, "s2": 20, "b1": 15, "b2": 22}
    fp = first_pass(groups, sharp)
    assert fp["a2"] == KEEPER and fp["a1"] == BLURRY and fp["a3"] == BLURRY and "a4" not in fp, fp
    assert fp["s2"] == BLURRY and "s1" not in fp
    assert fp["b2"] == BLURRY and fp["b1"] == BLURRY          # whole burst soft
    states = {"a2": "pick", "a4": "pick", "a1": "reject", "a3": "reject", "s1": "pick", "s2": "pick"}
    issues, summary = last_pass(groups, states, sharp, {"s1": 0.05})
    assert any("sharper" in m for m in issues["a4"]), issues
    assert "picked but looks soft" in issues["s2"]
    assert any("blown" in m for m in issues["s1"])
    assert issues["b1"] == ["still undecided"]
    print("assist tests passed", summary)


if __name__ == "__main__":
    test_assist()
