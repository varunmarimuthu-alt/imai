# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Tests of the pack tools with a pretend internet: python tools/test_pack_tools.py (needs numpy only)."""
from __future__ import annotations

import io
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import unittest
import urllib.error
import urllib.parse
import zipfile
from unittest import mock

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import build_model_pack as build  # noqa: E402
import get_sources  # noqa: E402
import snapshot_sources as snap  # noqa: E402

CODES = [a + b for a in "ABCDEFGHIJ" for b in "ABCDEFGHIJKLMNOPQRSTUVWXYZ"] + ["IN", "LK", "GB", "US", "CO", "ZZ"]
KEYS = {"Mammalia": 359, "Squamata": 1, "Testudines": 2, "Crocodylia": 3, "Amphibia": 131}


class Internet:
    """Answers like the real services; `down` is a word in the address that gives 503."""

    def __init__(self) -> None:
        self.down: str | None = None
        self.calls: list[str] = []

    def __call__(self, request, timeout=0):
        url = request.full_url
        self.calls.append(url)
        if self.down and self.down in url:
            raise urllib.error.HTTPError(url, 503, "Backend fetch failed", {}, None)
        if "country=ZZ" in url:                 # GeoNames lists countries that are no more; GBIF refuses them
            raise urllib.error.HTTPError(url, 400, "Bad Request", {}, None)
        body = self.answer(url)
        r = io.BytesIO(body)
        r.headers = {"Content-Length": str(len(body))}
        return r

    def answer(self, url: str) -> bytes:
        u = urllib.parse.urlparse(url)
        q = urllib.parse.parse_qs(u.query)
        if u.netloc == "api.gbif.org":
            return json.dumps(self.gbif(u.path, q)).encode()
        if u.netloc == "download.geonames.org":
            if url.endswith(".zip"):
                b = io.BytesIO()
                with zipfile.ZipFile(b, "w") as z:
                    z.writestr("cities1000.txt", "town\n")
                return b.getvalue()
            return ("# comment\n" + "".join(f"{c}\tX\t1\tX\tName {c}\n" for c in CODES)).encode()
        if u.netloc == "github.com":
            return b"{}"
        raise AssertionError(url)

    def gbif(self, path: str, q: dict) -> dict:
        if path.endswith("/species/match"):
            name = q["name"][0]
            if name in KEYS or name.endswith("idae"):
                return {"matchType": "EXACT", "usageKey": KEYS.get(name, 1000 + sum(map(ord, name))), "rank": "X"}
            return {"matchType": "HIGHERRANK", "usageKey": 44}
        offset = int((q.get("offset") or q.get("facetOffset"))[0])
        if path.endswith("/species/search"):
            taxon = int(q["highertaxonKey"][0])
            n = {212: 9500, 359: 5500, 1: 9500, 2: 300, 3: 30, 131: 7500}.get(taxon, 3000)
            rows = [{"key": taxon * 100000 + i, "canonicalName": f"Genus s{taxon}x{i}", "taxonomicStatus": "ACCEPTED",
                     "extinct": i % 50 == 49, "class": "C", "family": "F",
                     "vernacularNames": [{"language": "eng", "vernacularName": "A  name"}] if i % 2 else []}
                    for i in range(offset, min(offset + 1000, n))]
            return {"results": rows, "endOfRecords": offset + 1000 >= n}
        taxa = [int(t) for t in q["taxonKey"]]
        want = {(212, "IN"): 1500, (212, "CO"): 2200, (359, "IN"): 500, (1, "IN"): 600, (131, "IN"): 400}
        n = want.get((taxa[0], q["country"][0]), 800 if taxa[0] > 900 else 350)
        counts = [{"name": str(taxa[0] * 100000 + i), "count": 1 if i == 0 else 5}
                  for i in range(offset, min(offset + 1000, n))]
        return {"facets": [{"counts": counts}]}


def photos(out: str, _work: str, name: str, *_args: str) -> None:
    with zipfile.ZipFile(os.path.join(out, name), "w") as z:
        z.writestr("parity/a.jpg", b"\xff\xd8")
        z.writestr("photos.json", json.dumps({"parity": [{"path": "parity/a.jpg"}], "groups": {}}))


def bird_list(out: str, _work: str) -> None:
    with open(os.path.join(out, snap.BIRDS), "w") as f:
        f.write("code,common,scientific,order,family,aliases\n")


def detector(out: str, _work: str) -> None:
    with open(os.path.join(out, snap.DETECTOR), "w") as f:
        f.write("onnx")


def big_files(out: str) -> None:
    for n in [*snap.ZOO, "bioclip2-revision.txt"]:
        with open(os.path.join(out, n), "w") as f:
            f.write(n)


class PackTools(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.out, self.cache = (os.path.join(self.tmp.name, d) for d in ("sources", "cache"))
        self.net = Internet()
        for p in (mock.patch("urllib.request.urlopen", self.net), mock.patch("time.sleep"),
                  mock.patch.object(snap, "snapshot_photos", photos), mock.patch.object(snap, "snapshot_zoo", big_files),
                  mock.patch.object(snap, "snapshot_text_model", lambda _o: None),
                  mock.patch.object(snap, "snapshot_birdlist", bird_list),
                  mock.patch.object(snap, "snapshot_detector", detector), mock.patch.object(snap, "log"),
                  mock.patch.object(build, "log"), mock.patch.object(get_sources, "log")):
            p.start()
            self.addCleanup(p.stop)

    def snapshot(self, out: str | None = None, tag: str = "t-1", *more: str) -> dict:
        out = out or self.out
        with mock.patch.object(sys, "argv", ["x", "--out", out, "--cache", self.cache, "--tag", tag, *more]):
            snap.main()
        with open(os.path.join(out, "sources.json"), encoding="utf-8") as f:
            return json.load(f)

    def test_an_outage_keeps_what_was_fetched_and_the_next_run_carries_on(self) -> None:
        self.net.down = "country=GB"
        with self.assertRaises(SystemExit) as stop:
            self.snapshot()
        self.assertIn("mammals", str(stop.exception))
        self.assertFalse(os.path.exists(os.path.join(self.out, "sources.json")), "an unfinished snapshot has no index")
        self.assertTrue(os.path.exists(os.path.join(self.out, "gbif-amphibians-species.csv")), "others still tried")
        self.net.down = None
        self.net.calls.clear()
        index = self.snapshot()
        self.assertFalse([c for c in self.net.calls if "/species/search" in c or "country=AA" in c],
                         "nothing already answered is asked again")
        for g in (*snap.GROUPS, "birds"):
            with open(os.path.join(self.out, f"gbif-{g}-countries.json"), encoding="utf-8") as f:
                lists = json.load(f)
            self.assertIn("GB", lists, "a country that was down is not left out for good")
            self.assertNotIn("ZZ", lists)
        self.assertEqual(index["taxon_keys"]["reptiles"], [1, 2, 3], "missing names are left out")
        self.assertIn("CC-BY-4.0", index["files"][snap.BIRDS]["licence"])

    def test_a_wrong_count_stops_the_snapshot(self) -> None:
        with mock.patch.dict(KEYS, {"Mammalia": 2}), self.assertRaises(SystemExit) as stop:
            self.snapshot()
        self.assertIn("mammals", str(stop.exception))

    def test_the_builder_reads_the_snapshot_and_notices_a_changed_file(self) -> None:
        index = self.snapshot()
        self.assertEqual(build.check_sources(self.out)["tag"], "t-1")
        pack = os.path.join(self.tmp.name, "pack")
        os.makedirs(pack)
        for g in build.GROUPS:
            info = build.prepare_group(g, self.out, pack, index)
            with open(os.path.join(pack, info["country_lists"]), encoding="utf-8") as f:
                india = json.load(f)["IN"]
            self.assertLess(max(india), info["species_count"])
            with open(os.path.join(pack, info["species"]), encoding="utf-8") as f:
                self.assertNotIn("x0,", f.read(), "no English name and no two records anywhere: left out")
        self.assertFalse(build.prepare_group("amphibians", self.out, pack, index)["enabled_by_default"])
        self.assertEqual(len(build.test_photos(self.out, self.cache)["parity"]), 1)
        with open(os.path.join(self.out, "gbif-mammals-species.csv"), "a") as f:
            f.write("x")
        with self.assertRaises(SystemExit):
            build.check_sources(self.out)

    def test_fetching_the_snapshot_refuses_a_file_that_does_not_match(self) -> None:
        lock = os.path.join(self.tmp.name, "lock.json")
        with open(lock, "w") as f:
            json.dump({"snapshots": [{"tag": "t-1", "sha256": "0" * 64}]}, f)
        with mock.patch.object(sys, "argv", ["x", "--out", self.out, "--lock", lock]), self.assertRaises(OSError):
            get_sources.main()
        self.assertFalse(os.path.exists(os.path.join(self.out, "sources.json")))

    def test_a_later_snapshot_adds_to_an_earlier_one(self) -> None:
        old, new, both = (os.path.join(self.tmp.name, d) for d in ("old", "new", "both"))
        self.snapshot(old, "t-1")
        for name in ("detector.zip", "birds-species.csv"):               # as the first real snapshot had
            with open(os.path.join(old, name), "w") as f:
                f.write("old")
        with mock.patch.object(snap, "origin", lambda n: (n, "x")):
            self.snapshot(old, "t-1")
        self.net.calls.clear()
        index = self.snapshot(new, "t-2", "--only", "detector,birdlist")
        self.assertFalse(self.net.calls, "nothing else is asked for")
        self.assertEqual(sorted(index["files"]), sorted([snap.BIRDS, snap.DETECTOR]))
        with self.assertRaises(SystemExit):
            self.snapshot(new, "t-2", "--only", "everything")

        def release(url: str, dest: str, algo: str, want: str) -> None:
            tag, name = url.removeprefix(get_sources.RELEASES).split("/")
            shutil.copy(os.path.join({"t-1": old, "t-2": new}[tag], name), dest)
            self.assertEqual(snap.sha256(dest), want)
        lock = os.path.join(self.tmp.name, "lock.json")
        with open(lock, "w") as f:
            json.dump({"snapshots": [{"tag": t, "sha256": snap.sha256(os.path.join(d, "sources.json"))}
                                     for t, d in (("t-1", old), ("t-2", new))]}, f)
        with mock.patch.object(sys, "argv", ["x", "--out", both, "--lock", lock]), \
                mock.patch.object(get_sources, "download", release):
            get_sources.main()
        index = build.check_sources(both)
        self.assertEqual(index["tag"], "t-1+t-2")
        self.assertIn("mammals", index["taxon_keys"])
        self.assertNotIn("detector.zip", os.listdir(both), "replaced files are not even fetched")
        self.assertIn("gbif-mammals-species.csv", index["files"])

    def test_the_bird_list_is_read_from_avilist(self) -> None:
        head = ["Sequence", "Taxon_rank", "Order", "Family", "Scientific_name", "English_name_AviList",
                "English_name_Clements_v2024", "English_name_BirdLife_v9", "Extinct_or_possibly_extinct",
                "Species_code_Cornell_Lab"]
        rows: list[list] = [["AviList"], head,
                            [1, "order", "O", None, "O"],
                            [2, "species", "O", "F", "Genus a", "Jerdon's Bush Lark", "Jerdon's Bushlark", "Jerdon Lark",
                             None, "jerbus2"],
                            [3, "species", "O", "F", "Genus gone", "Dodo", "Dodo", None, "Extinct", "dodo1"],
                            [4, "species", "O", "F", "Genus new", "New Bird", None, None, None, None],
                            [5, "subspecies", "O", "F", "Genus a a", None, None, None, None, None]]
        rows += [[9, "species", "O", "F", f"Genus x{i}", f"X{i}", f"X{i}", None, None, f"c{i}"] for i in range(10600)]
        out = snap.avilist_rows(rows)
        self.assertEqual(len(out), 10602)
        self.assertEqual((out[0]["common"], out[0]["aliases"]), ("Jerdon's Bushlark", "Jerdon Lark"))
        self.assertEqual((out[1]["common"], out[1]["code"]), ("New Bird", "avl-genus-new"))
        for bad in (rows[:50], rows[2:], [rows[0], [c for c in head if "Clements" not in c], *rows[2:]]):
            with self.assertRaises(SystemExit):
                snap.avilist_rows(bad)

    def test_english_names_are_the_ones_lists_agree_on(self) -> None:
        def names(sci: str, *found: str) -> list[str]:
            return snap.english_names({"canonicalName": sci, "vernacularNames": [
                {"language": "eng", "vernacularName": n} for n in found] + [{"language": "fra", "vernacularName": "Non"}]})
        self.assertEqual(names("Macaca radiata", "diluta", "Bonnet Macaque", "bonnet macaque")[0], "Bonnet Macaque")
        many = names("Calotes versicolor", "Eastern garden lizard, Changeable lizard, Oriental garden lizard",
                     "Oriental Garden Lizard", "Bloodsucker")
        self.assertEqual(many[0], "Oriental Garden Lizard")
        self.assertIn("Bloodsucker", many)
        self.assertEqual(names("Lutra lutra", "Otter", "river otter", "River Otter"), ["River Otter", "Otter"])
        self.assertEqual(names("Vulpes vulpes", "red fox (Europe)", "Vulpes vulpes", "X1"), ["Red Fox"])
        self.assertEqual(names("Macaca radiata", "diluta"), [], "a subspecies is no name")
        self.assertEqual(names("Python molurus"), [])

    def test_birds_moved_to_another_genus_keep_their_countries(self) -> None:
        rows = [{"scientific": s, "family": f} for s, f in (
            ("Accipiter nisus", "Accipitridae"), ("Tachyspiza badia", "Accipitridae"), ("Halcyon badia", "Alcedinidae"),
            ("Tachyspiza virgata", "Accipitridae"), ("Strix virgata", "Strigidae"), ("Falco tinnunculus", "Falconidae"),
            ("Bubo bubo", "Strigidae"), ("Aquila alba", "Accipitridae"), ("Milvus albus", "Accipitridae"))]
        names = [("Accipiter nisus", 1, True), ("Accipiter badius", 2, True), ("Accipiter virgatus", 3, True),
                 ("Falco virgatus", 3, False), ("Falco tinnunculus", 4, True), ("Bubo bubo", 5, True),
                 ("Falco bubo", 5, False), ("Accipiter album", 6, True), ("Unknown badius", 7, True)]
        links = build.link_birds(rows, names)
        self.assertEqual(links[2], [1], "the Shikra, not the kingfisher of the same name")
        self.assertEqual(links[3], [3], "the Besra, though owls were once in Falco too")
        self.assertNotIn(6, links, "two birds fit: no guess")
        self.assertNotIn(7, links, "a genus nobody knows")

    def test_the_offline_package_holds_everything_and_checks_it(self) -> None:
        import make_offline_package as mp
        d = {n: os.path.join(self.tmp.name, n) for n in ("bin", "rt", "pack")}
        for p in (*d.values(), os.path.join(d["rt"], "capi")):
            os.makedirs(p, exist_ok=True)
        for p in ("bin/imai", "bin/imai-cli", "rt/capi/libonnxruntime.so.1", "rt/LICENSE", "rt/ThirdPartyNotices.txt",
                  "pack/a.onnx", "pack/b.csv", "pack/left-over.txt"):
            with open(os.path.join(self.tmp.name, p), "w") as f:
                f.write(p)
        manifest = {"version": "v", "packs": {g: {"files": {n: {"sha256": snap.sha256(os.path.join(d["pack"], n))}}}
                                              for g, n in (("shared", "a.onnx"), ("birds", "b.csv"))}}

        def make(name: str) -> str:
            with open(os.path.join(d["pack"], "manifest.json"), "w") as f:
                json.dump(manifest, f)
            out = os.path.join(self.tmp.name, name)
            with mock.patch.object(sys, "argv", ["x", "--bin", d["bin"], "--runtime", d["rt"], "--pack", d["pack"],
                                                 "--out", out]), mock.patch("builtins.print"):
                mp.main()
            return out
        out = make("one")
        self.assertEqual(sorted(os.listdir(os.path.join(out, "models"))), ["a.onnx", "b.csv", "manifest.json"])
        for n in ("libonnxruntime.so", "LICENSE.txt", "README.txt", "check-my-photos.sh"):
            self.assertTrue(os.path.exists(os.path.join(out, n)), n)
        manifest["packs"]["birds"]["files"]["b.csv"]["sha256"] = "0" * 64
        with self.assertRaises(SystemExit):
            make("two")

    def test_text_embeddings_resume(self) -> None:
        import types
        enc = build.TextEncoder.__new__(build.TextEncoder)
        enc.cache, enc.salt, enc.done = self.tmp.name, "s", {}
        asked: list[int] = []

        class T:                                # stands in for a torch tensor
            def __init__(self, n: int) -> None:
                self.n = n

            def float(self) -> "T":
                return self

            def numpy(self) -> np.ndarray:
                return np.ones((self.n, 4), np.float32)

        def encode_text(names: list[str]) -> T:
            asked.append(len(names))
            if stop and len(asked) > 5:
                raise KeyboardInterrupt
            return T(len(names))
        enc.model, enc.tokenizer = types.SimpleNamespace(encode_text=encode_text), list
        torch = types.ModuleType("torch")
        torch.no_grad = mock.MagicMock()
        torch.nn = types.SimpleNamespace(functional=types.SimpleNamespace(normalize=lambda t, dim: t))
        names = [f"n{i}" for i in range(2500)]
        with mock.patch.dict(sys.modules, {"torch": torch}):
            stop = True
            with self.assertRaises(KeyboardInterrupt):
                enc(names, "birds")
            stop = False
            asked.clear()
            with mock.patch.dict(sys.modules, {"open_clip": types.SimpleNamespace(__version__="1")}):
                again = build.TextEncoder(enc.model, list, self.tmp.name, "r")
            self.assertEqual(len(again.done), 1024, "kept on disk")
            again.salt = "s"
            self.assertEqual(again(names[::-1], "birds").shape, (2500, 4))
            self.assertEqual(sum(asked), 2500 - 1024, "a finished name is not embedded again, whatever the order")

    def test_the_build_cannot_go_online(self) -> None:
        # In a process of its own: closing the network is for good.
        code = ("import sys; sys.path.insert(0, sys.argv[1]); import build_model_pack as b, urllib.request\n"
                "b.close_network()\n"
                "try: urllib.request.urlopen('http://127.0.0.1:9/')\n"
                "except OSError as e: print(e)")
        out = subprocess.run([sys.executable, "-c", code, HERE], capture_output=True, text=True, check=True).stdout
        self.assertIn("must not use the network", out)
        self.assertTrue(callable(socket.create_connection))


if __name__ == "__main__":
    unittest.main()
