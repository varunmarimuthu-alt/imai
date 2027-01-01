# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Fetch the pinned source snapshots (tools/sources.lock.json) from Imai's own releases, checking every file.

Usage: python tools/get_sources.py --out sources
The lock names one or more snapshots, oldest first; a later one adds files and says which earlier ones it
replaces. Files already there and whole are kept. Everything comes from github.com/varunmarimuthu-alt/imai/releases.
"""
from __future__ import annotations

import argparse
import json
import os

from snapshot_sources import download, log, sha256, write_text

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

    index: dict = {"format": 1, "files": {}}
    where: dict[str, str] = {}
    for snap in lock["snapshots"]:
        base = f"{RELEASES}{snap['tag']}/"
        part = f"{snap['tag']}.json"
        get(part, base + "sources.json", snap["sha256"])
        with open(os.path.join(args.out, part), encoding="utf-8") as f:
            one = json.load(f)
        for name in one.get("replaces", []):
            index["files"].pop(name, None)
        index["files"].update(one["files"])
        where.update(dict.fromkeys(one["files"], base))
        if "taxon_keys" in one:
            index["taxon_keys"] = one["taxon_keys"]
        index["made"] = one["made"]
    index["tag"] = "+".join(s["tag"] for s in lock["snapshots"])
    for name, e in index["files"].items():
        get(name, where[name] + name, e["sha256"])
    write_text(os.path.join(args.out, "sources.json"), json.dumps(index, indent=1) + "\n")
    log(f"sources ready: {index['tag']}, {len(index['files'])} files")


if __name__ == "__main__":
    main()
