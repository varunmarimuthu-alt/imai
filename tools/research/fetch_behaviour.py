# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Fetch free photos of animals by what they do, from Wikimedia Commons, to train and test the behaviour tags and
the eye finder. Research only: no photo is part of Imai. photos.json keeps every photo's page, author and licence.

  python tools/research/fetch_behaviour.py <out>
"""
from __future__ import annotations

import json
import os
import sys
import time
import urllib.parse

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from fetch_test_photos import API, get, shareable  # noqa: E402

WIDTH = 1280
QUERIES = {
    "flight": ['deepcat:"Birds in flight"', 'deepcat:"Flying birds"', '"in flight" bird haswbstatement:P6731=Q63348069'],
    "feeding": ['deepcat:"Birds eating"', 'deepcat:"Mammals eating"', 'deepcat:"Animals with prey"',
                'deepcat:"Birds with prey"', '"feeding on" bird haswbstatement:P6731=Q63348069'],
    "young": ['@intitle:"feeding" intitle:"chicks"', '@intitle:"birds" intitle:"juveniles" intitle:"feeding"',
              '@intitle:"with juveniles"', '@intitle:"with cubs"', '@intitle:"with calves"', '@intitle:"with young"',
              '@intitle:"parental care"', '@intitle:"mother" intitle:"juvenile"', '@intitle:"with chicks"',
              '"with chicks" bird', '"with cub" lion OR tiger OR bear OR leopard', '"with calf" elephant OR rhino OR deer',
              '"feeding chick" OR "feeding chicks" OR "feeding young" bird', '"with baby" monkey OR macaque OR langur'],
    "fighting": ['deepcat:"Animals fighting"', 'deepcat:"Birds fighting"', 'deepcat:"Fighting animals"',
                 '"fighting" bird OR deer OR tiger OR elephant wildlife', 'deepcat:"Animal aggression"'],
    "plain": ['"bird" perched haswbstatement:P6731=Q63348069', 'deepcat:"Perched birds"',
              'mammal wildlife portrait haswbstatement:P6731=Q63348069', 'deer OR monkey OR squirrel haswbstatement:P6731=Q63348069'],
}
EACH = 110


def categories(query: str) -> list[str]:
    """Names of categories, for a query that starts with @."""
    q = {"action": "query", "list": "search", "srnamespace": "14", "srlimit": "12", "srsearch": query, "format": "json"}
    return [h["title"].removeprefix("Category:") for h in ask(q).get("query", {}).get("search", [])]


def ask(q: dict) -> dict:
    """An answer; "too busy" is waited out."""
    reply: dict = {}
    for attempt in range(6):
        reply = json.loads(get(API + "?" + urllib.parse.urlencode(q)))
        if "error" not in reply:
            break
        time.sleep(20 * (attempt + 1))
    else:
        print("gave up", q.get("gsrsearch") or q.get("srsearch"), flush=True)
    return reply


def search(query: str, offset: int) -> list[dict]:
    q = {"action": "query", "generator": "search", "gsrnamespace": "6", "gsrlimit": "50", "gsroffset": str(offset),
         "gsrsearch": f"filetype:bitmap {query}", "prop": "imageinfo", "iiprop": "url|extmetadata|size|mime",
         "iiurlwidth": str(WIDTH), "format": "json"}
    reply = ask(q)
    return sorted(reply.get("query", {}).get("pages", {}).values(), key=lambda p: p.get("index", 0))


def main() -> None:
    out, only = sys.argv[1], sys.argv[2:]
    rows, seen = [], set()
    if os.path.exists(os.path.join(out, "photos.json")):
        with open(os.path.join(out, "photos.json"), encoding="utf-8") as f:
            rows = [r for r in json.load(f) if r["kind"] not in only]
        seen = {r["file"] for r in rows}
    for kind, queries in QUERIES.items():
        if only and kind not in only:
            continue
        found = [c for q in queries if q.startswith("@") for c in categories(q[1:])]
        print(kind, "categories", found, flush=True)
        queries = [f'incategory:"{c}"' for c in dict.fromkeys(found)] + [q for q in queries if not q.startswith("@")]
        os.makedirs(os.path.join(out, kind), exist_ok=True)
        got: list[dict] = []
        for query in queries:
            before = len(got)
            for offset in (0, 50):
                pages = search(query, offset)
                time.sleep(2)
                for page in pages:
                    ii = (page.get("imageinfo") or [{}])[0]
                    meta = ii.get("extmetadata", {})
                    val = lambda k, m=meta: (m.get(k, {}).get("value") or "").strip()  # noqa: E731
                    row = {"file": page["title"].removeprefix("File:"), "url": ii.get("thumburl") or ii.get("url"),
                           "licence": val("LicenseShortName"), "author": val("Artist")[:200], "kind": kind,
                           "query": query, "categories": val("Categories")[:600]}
                    if (ii.get("mime") != "image/jpeg" or ii.get("width", 0) < 1000 or row["file"] in seen
                            or not shareable(row)):
                        continue
                    # A few of one photographer at most, or their style would be learned.
                    if sum(r["author"] == row["author"] for r in got) >= 12:
                        continue
                    seen.add(row["file"])
                    got.append(row)
                if len(got) - before > 60 or not pages:
                    break
            print(kind, query, len(got) - before, flush=True)
        step = max(1, len(got) // EACH)
        for n, row in enumerate(got[::step][:EACH]):
            name = f"{kind}_{n:03}.jpg"
            try:
                data = get(row["url"])
            except Exception as ex:  # noqa: BLE001 - one photo less
                print("skipped", row["file"], ex, flush=True)
                continue
            with open(os.path.join(out, kind, name), "wb") as f:
                f.write(data)
            rows.append(row | {"name": name})
            time.sleep(1)
        with open(os.path.join(out, "photos.json"), "w", encoding="utf-8") as f:
            json.dump(rows, f, indent=1, ensure_ascii=False)
        print(kind, len([r for r in rows if r["kind"] == kind]), "photos", flush=True)


if __name__ == "__main__":
    main()
