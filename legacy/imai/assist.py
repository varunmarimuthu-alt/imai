# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Automatic first pass (before you cull) and last pass (after you cull).
Both only SUGGEST: nothing is copied or rejected until you confirm."""
from __future__ import annotations

KEEPER, BLURRY = "keeper", "blurry"


def _median(vals):
    v = sorted(vals)
    if not v:
        return 0.0
    m = len(v) // 2
    return v[m] if len(v) % 2 else (v[m - 1] + v[m]) / 2


def first_pass(groups, sharp, blur_ratio=0.6, floor=0.25):
    """groups: list of bursts (lists of paths, singles included); sharp: path -> score.
    Returns {path: 'keeper' | 'blurry'}.
      keeper  = sharpest frame of a burst (unless the whole burst is soft)
      blurry  = below `blur_ratio` of its burst's best, or below `floor` x the folder's
                median sharpness (catches soft single frames and soft bursts)."""
    known_all = [s for s in sharp.values() if s]
    med = _median(known_all)
    out = {}
    for g in groups:
        known = {p: sharp[p] for p in g if sharp.get(p) is not None}
        if not known:
            continue
        best = max(known, key=lambda p: known[p])
        if len(g) > 1:
            for p, s in known.items():
                if p != best and s < blur_ratio * known[best]:
                    out[p] = BLURRY
            out[best] = KEEPER
        for p, s in known.items():
            if med and s < floor * med:
                out[p] = BLURRY
    return out


def last_pass(groups, states, sharp, hist_clip=None, blur_ratio=0.6, floor=0.25, clip_limit=0.02):
    """Checks your decisions. states: path -> 'pick' | 'reject' | None.
    Returns {path: [issue, ...]} and a summary dict of counts."""
    hist_clip = hist_clip or {}
    med = _median([s for s in sharp.values() if s])
    issues: dict[str, list[str]] = {}

    def add(p, msg):
        issues.setdefault(p, []).append(msg)

    for g in groups:
        picks = [p for p in g if states.get(p) == "pick"]
        if len(g) > 1 and len(picks) > 1:
            scored = [p for p in picks if sharp.get(p) is not None]
            if scored:
                best = max(scored, key=lambda p: sharp[p])
                for p in picks:
                    if p != best:
                        add(p, f"another pick in this burst is sharper ({best.replace(chr(92), '/').rsplit('/', 1)[-1]})")
        known = {p: sharp[p] for p in g if sharp.get(p) is not None}
        best_s = max(known.values()) if known else None
        for p in picks:
            s = sharp.get(p)
            if s is None:
                continue
            if med and s < floor * med:
                add(p, "picked but looks soft")
            elif len(g) > 1 and best_s and s < blur_ratio * best_s:
                add(p, "picked but much softer than the burst's best")
            if hist_clip.get(p, 0) > clip_limit:
                add(p, f"picked with {hist_clip[p] * 100:.1f}% blown highlights")
        for p in g:
            if states.get(p) is None:
                add(p, "still undecided")
    summary: dict[str, int] = {}
    for lst in issues.values():
        for m in lst:
            key = m.split(" (")[0] if m.startswith("another pick") else (
                "blown highlights" if "blown highlights" in m else m)
            summary[key] = summary.get(key, 0) + 1
    return issues, summary
