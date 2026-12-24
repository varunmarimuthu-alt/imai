# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Fetch the pinned source snapshot (tools/sources.lock.json) from Imai's own releases, checking every file.

Usage: python tools/get_sources.py --out sources
Files already there and whole are kept. Everything comes from github.com/varunmarimuthu-alt/imai/releases.
"""
from __future__ import annotations

import argparse
import json
import os

from snapshot_sources import download, log, sha256

HERE = os.path.dirname(os.path.abspath(__file__))
RELEASES = "https://github.com/varunmarimuthu-alt/imai/releases/download/"


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--lock", default=os.path.join(HERE, "sources.lock.json"))
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    with open(args.lock, encoding="utf-8") as f:
        lock = json.load(f)

    def get(name: str, url: str, want: str) -> None:
        dest = os.path.join(args.out, name)
        if os.path.exists(dest) and sha256(dest) == want:
            return
        if not url.startswith(RELEASES) or os.path.basename(name) != name:
            raise SystemExit(f"refusing {name} from {url}")
        download(url, dest, "sha256", want)

    base = f"{RELEASES}{lock['tag']}/"
    get("sources.json", base + "sources.json", lock["sha256"])
    with open(os.path.join(args.out, "sources.json"), encoding="utf-8") as f:
        index = json.load(f)
    for name, e in index["files"].items():
        get(name, base + name, e["sha256"])
    get("birds-species.csv", index["bird_list"]["url"], index["bird_list"]["sha256"])
    log(f"sources ready: {lock['tag']}, {len(index['files']) + 1} files")


if __name__ == "__main__":
    main()
