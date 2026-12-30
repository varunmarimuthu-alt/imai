# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Fetch the identification test photos listed in tools/test_photos.json. Runs in CI.

Writes <out>/parity/<file> (the four bird photos Imai 1.x was checked on) and
<out>/groups/<group>/<species or order>/<file> (one photo per group), plus <out>/photos.json with
each photo's source, licence, author and path (relative to <out>). Every group photo must be public domain or CC0 by the
Commons API's own licence field; the build fails otherwise.
"""
from __future__ import annotations

import argparse
import json
import os
import time
import urllib.parse
import urllib.request

API = "https://commons.wikimedia.org/w/api.php"
UA = {"User-Agent": "Imai test-photo fetcher (github.com/varunmarimuthu-alt/imai)"}
FREE = ("public domain", "pd", "cc0")
THUMB = 1920          # one of Wikimedia's standard thumbnail widths (https://w.wiki/GHai)

EXTRA_MINUTES = 60    # the router's extra photos are worth no more waiting than this


def get(url: str, timeout: int = 120) -> bytes:
    for attempt in range(7):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=timeout) as r:  # noqa: S310
                return r.read()
        except Exception as ex:  # noqa: BLE001 - Commons rate-limits bursts: wait and retry
            if attempt == 6:
                raise
            wait = 30 * (attempt + 1)
            retry_after = getattr(getattr(ex, "headers", None), "get", lambda _k: None)("Retry-After")
            if retry_after and str(retry_after).isdigit():
                wait = max(wait, int(retry_after))
            print("retry in", wait, "s:", url[:90], ex, flush=True)
            time.sleep(wait)
    raise AssertionError


def info(title: str) -> dict | None:
    q = {"action": "query", "titles": f"File:{title}", "prop": "imageinfo", "iiprop": "url|extmetadata|size|mime",
         "iiurlwidth": str(THUMB), "format": "json"}
    pages = json.loads(get(API + "?" + urllib.parse.urlencode(q)))["query"]["pages"]
    page = next(iter(pages.values()))
    if "imageinfo" not in page:
        return None
    ii = page["imageinfo"][0]
    meta = ii.get("extmetadata", {})
    val = lambda k: (meta.get(k, {}).get("value") or "").strip()  # noqa: E731
    # A standard thumbnail size, as Wikimedia asks of automated downloads (the original if smaller).
    return {"file": title, "url": ii.get("thumburl") or ii["url"], "mime": ii.get("mime"), "width": ii.get("width"),
            "licence": val("LicenseShortName"), "author": val("Artist")[:200],
            "page": f"https://commons.wikimedia.org/wiki/File:{urllib.parse.quote(title)}"}


def is_free(i: dict) -> bool:
    lic = i["licence"].lower()
    return any(lic == f or lic.startswith(f + " ") or lic.startswith(f + "-") for f in FREE) or "public domain" in lic


def shareable(i: dict) -> bool:
    """Free to pass on with attribution (the parity photos): public domain, CC0, CC BY or CC BY-SA."""
    lic = i["licence"].lower()
    return is_free(i) or (lic.startswith("cc by") and "nc" not in lic and "nd" not in lic)


def find(query: str, limit: int, give_up: float = float("inf")) -> list[str]:
    """JPEG titles for a Commons search. "Search is currently too busy" comes as an ordinary answer with an
    error in it, so it is waited out here rather than taken for "nothing found"."""
    q = {"action": "query", "list": "search", "srnamespace": "6", "srlimit": str(limit), "format": "json",
         "srsearch": query}
    reply: dict = {}
    for attempt in range(6):
        reply = json.loads(get(API + "?" + urllib.parse.urlencode(q)))
        if "query" in reply:
            return [h["title"].removeprefix("File:") for h in reply["query"]["search"]
                    if h["title"].lower().endswith((".jpg", ".jpeg"))]
        print("search busy:", query, json.dumps(reply)[:200], flush=True)
        if time.monotonic() > give_up:
            break
        time.sleep(30 * (attempt + 1))
    print("search failed:", query, flush=True)
    return []


def search(text: str) -> list[str]:
    """File titles for `text`: files marked public domain first, then any (each is checked)."""
    titles: list[str] = []
    for query in (f'"{text}" haswbstatement:P6216=Q19652', f'"{text}" filetype:bitmap', text):
        titles += find(query, 30)
        time.sleep(1)
    return list(dict.fromkeys(titles))


def fetch_extra(names: dict[str, list[str]], out: str) -> None:
    """Up to two 'quality images' for each name, for testing the router. What is already in `out` is kept."""
    os.makedirs(out, exist_ok=True)
    listing = os.path.join(out, "photos.json")
    report: list[dict] = []
    if os.path.exists(listing):
        with open(listing, encoding="utf-8") as f:
            report = json.load(f)
    done = {r["name"] for r in report}
    give_up = time.monotonic() + EXTRA_MINUTES * 60
    for label, texts in names.items():
        for text in texts:
            if text in done or time.monotonic() > give_up:
                continue
            taken = 0
            for title in find(f'"{text}" haswbstatement:P6731=Q63348069', 6, give_up):
                time.sleep(5)
                i = info(title)
                if taken == 2 or not i or i["mime"] != "image/jpeg" or not shareable(i):
                    continue
                folder = label.replace(" ", "-")
                i.update(label=label, name=text)
                i["path"] = f"{folder}/" + save(i, os.path.join(out, folder))
                report.append(i)
                taken += 1
                with open(listing, "w", encoding="utf-8") as f:
                    json.dump(report, f, indent=1)
            print(f"extra {label}: {text}: {taken}", flush=True)
            time.sleep(10)
    if len(report) < 12:
        raise SystemExit(f"only {len(report)} extra photos found")


def fetch_mammals(names: list[str], out: str) -> None:
    """Up to three 'quality' or 'featured' images of each mammal, as groups/mammals/<species>/<file>."""
    give_up = time.monotonic() + EXTRA_MINUTES * 60
    for name in names:
        taken: list[str] = []
        titles = find(f'"{name}" haswbstatement:P6731=Q63348069', 12, give_up)
        titles += find(f'"{name}" filetype:bitmap', 12, give_up)
        for title in dict.fromkeys(titles):
            low = title.lower()
            if any(w in low for w in ("skull", "map", "track", "skeleton", "drawing", "stamp", "museum", "dung", "zoo")):
                continue
            time.sleep(2)
            i = info(title)
            if not i or i["mime"] != "image/jpeg" or not shareable(i):
                continue
            save(i, os.path.join(out, "groups", "mammals", name))
            taken.append(title)
            if len(taken) == 3:
                break
        print(f"{name}: {taken}", flush=True)
        if time.monotonic() > give_up:
            break


def save(i: dict, dest: str) -> str:
    os.makedirs(dest, exist_ok=True)
    name = "".join(c if c.isalnum() or c in "._-" else "_" for c in i["file"])
    path = os.path.join(dest, name)
    data = get(i["url"], 300)
    if not data.startswith(b"\xff\xd8"):
        raise SystemExit(f"{i['file']} is not a JPEG")
    with open(path, "wb") as f:
        f.write(data)
    return name


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--list", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "test_photos.json"))
    ap.add_argument("--extra", action="store_true", help="the router's extra photos instead")
    ap.add_argument("--mammals", action="store_true", help="mammals to name instead")
    args = ap.parse_args()
    with open(args.list, encoding="utf-8") as f:
        spec = json.load(f)
    if args.mammals:
        fetch_mammals(spec["mammals"], args.out)
        return
    if args.extra:
        fetch_extra(spec["extra"], args.out)
        return
    report = {"parity": [], "groups": {}}
    for p in spec["parity"]:
        i = info(p["file"])
        if i is None:
            print("parity photo missing on Commons:", p["file"], flush=True)
            continue
        i.update(p)
        if not shareable(i):
            raise SystemExit(f"{p['file']}: licence {i['licence']!r} does not allow passing the photo on")
        i["path"] = "parity/" + save(i, os.path.join(args.out, "parity"))
        report["parity"].append(i)
        time.sleep(5)
    for group, g in spec["groups"].items():
        label = g.get("order") or g.get("scientific") or g["search"]
        chosen = None
        for c in g["candidates"]:
            i = info(c["file"])
            if i and is_free(i) and i["mime"] == "image/jpeg":
                chosen, label = i, c.get("scientific", label)
                break
            print(f"{group}: candidate {c['file']} not usable ({i and i['licence']})", flush=True)
            time.sleep(1)
        if chosen is None and g.get("search"):
            for title in search(g["search"]):
                i = info(title)
                if i and is_free(i) and i["mime"] == "image/jpeg":
                    chosen = i
                    print(f"{group}: found by search, pin it in test_photos.json: {title}", flush=True)
                    break
                time.sleep(1)
        if chosen is None:
            raise SystemExit(f"no public-domain test photo for {group}")
        chosen["label"] = label
        sub = "insects" if group == "insects" else group
        chosen["path"] = f"groups/{sub}/{label}/" + save(chosen, os.path.join(args.out, "groups", sub, label))
        report["groups"][group] = chosen
        print(f"{group}: {chosen['file']} ({chosen['licence']})", flush=True)
        time.sleep(5)
    if len(report["parity"]) < 4:
        raise SystemExit("not all four parity photos could be fetched")
    with open(os.path.join(args.out, "photos.json"), "w", encoding="utf-8") as f:
        json.dump(report, f, indent=1)


if __name__ == "__main__":
    main()
