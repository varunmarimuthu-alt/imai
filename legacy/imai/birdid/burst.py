# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Identify one frame per burst and share the answer: bursts are the same bird, seconds apart."""
from __future__ import annotations

from collections.abc import Mapping, Sequence


def representatives(groups: Sequence[Sequence[str]], picks: set[str],
                    sharpness: Mapping[str, float | None]) -> dict[str, list[str]]:
    """For each burst, the sharpest picked frame -> all picked frames of that burst.

    Frames not in `picks` are ignored (bird ID runs on Picks only). A frame with no sharpness score
    loses to any frame that has one; ties keep the earlier frame.
    """
    out: dict[str, list[str]] = {}
    for g in groups:
        members = [p for p in g if p in picks]
        if not members:
            continue
        best = members[0]
        for p in members[1:]:
            s, b = sharpness.get(p), sharpness.get(best)
            if s is not None and (b is None or s > b):
                best = p
        out[best] = members
    return out
