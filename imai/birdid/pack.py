# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""The model pack: a folder with manifest.json, the ONNX models, the species list and its text embeddings.

Packs are built by tools/export_models.py (in CI) and published as GitHub release assets. Imai downloads a
pack once into its own cache folder and checks every file's SHA-256 before using it. Nothing else is written.
"""
from __future__ import annotations

import hashlib
import json
import os
import sys
import urllib.request
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

import numpy as np

from .classifier import Classifier
from .detector import DetectorSpec
from .lists import load_country_lists, load_gbif_keys
from .places import Gazetteer
from .engine import Engine, EngineConfig
from .runtime import OnnxRunner
from .taxonomy import Taxonomy

FORMAT = 1
MANIFEST = "manifest.json"
DEFAULT_BASE_URL = "https://github.com/varunmarimuthu-alt/imai/releases/download/models-v2/"
CHUNK = 1 << 20

Progress = Callable[[int, int, str], None]       # bytes done, bytes total, file name
Cancelled = Callable[[], bool]


class PackError(Exception):
    pass


def default_models_dir() -> str:
    if sys.platform == "win32":
        base = os.environ.get("LOCALAPPDATA") or os.path.expanduser("~\\AppData\\Local")
        return os.path.join(base, "Imai", "models")
    if sys.platform == "darwin":
        return os.path.expanduser("~/Library/Caches/Imai/models")
    return os.path.join(os.environ.get("XDG_CACHE_HOME") or os.path.expanduser("~/.cache"), "imai", "models")


def _safe_name(name: str) -> str:
    """Pack file names are plain names: no folders, no '..', so a manifest can never point outside the pack."""
    if not name or name != os.path.basename(name) or name in (".", "..") or "/" in name or "\\" in name:
        raise PackError(f"unsafe file name in manifest: {name!r}")
    return name


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(CHUNK), b""):
            h.update(block)
    return h.hexdigest()


@dataclass
class Pack:
    folder: str
    manifest: dict[str, Any]

    @property
    def version(self) -> str:
        return str(self.manifest.get("version", "?"))

    def path(self, name: str) -> str:
        return os.path.join(self.folder, _safe_name(name))

    @classmethod
    def load(cls, folder: str, verify_hashes: bool = False) -> Pack:
        try:
            with open(os.path.join(folder, MANIFEST), encoding="utf-8") as f:
                manifest = json.load(f)
        except (OSError, ValueError) as ex:
            raise PackError(f"no usable model pack in {folder}: {ex}") from ex
        validate_manifest(manifest)
        pack = cls(folder, manifest)
        for name, info in manifest["files"].items():
            p = pack.path(name)
            if not os.path.isfile(p) or os.path.getsize(p) != int(info["bytes"]):
                raise PackError(f"model file missing or incomplete: {name}")
            if verify_hashes and sha256_file(p) != info["sha256"]:
                raise PackError(f"model file damaged (checksum mismatch): {name}")
        return pack

    @property
    def has_places(self) -> bool:
        return bool(self.manifest.get("places"))

    def gazetteer(self) -> Gazetteer:
        return Gazetteer.from_csv(self.path(self.manifest["places"]["gazetteer"]))

    def country_lists(self) -> dict[str, list[int]]:
        return load_country_lists(self.path(self.manifest["places"]["country_lists"]))

    def gbif_keys(self) -> dict[int, list[int]]:
        return load_gbif_keys(self.path(self.manifest["places"]["gbif_keys"]))

    def country_names(self) -> dict[str, str]:
        return {str(k): str(v) for k, v in (self.manifest["places"].get("country_names") or {}).items()}

    def engine(self, config: EngineConfig | None = None, allow_gpu: bool = True, threads: int = 0) -> Engine:
        m = self.manifest
        c, t = m["classifier"], m["text"]
        taxonomy = Taxonomy.from_csv(self.path(t["species"]))
        text = np.load(self.path(t["embeddings"]), allow_pickle=False)
        runner = OnnxRunner(self.path(c["file"]), c["input"], allow_gpu, threads)
        classifier = Classifier(runner, text, int(c["size"]), tuple(c["mean"]), tuple(c["std"]),
                                float(c["logit_scale"]))
        det = m.get("detector")
        detector = OnnxRunner(self.path(det["file"]), det["input"], allow_gpu, threads) if det else None
        spec = DetectorSpec(int(det["size"]), det["layout"], det["channels"], int(det.get("pad", 114)),
                            int(det.get("animal_class", 0))) if det else None
        return Engine(taxonomy, classifier, detector, config, spec)


def validate_manifest(m: Any) -> None:
    if not isinstance(m, dict) or m.get("format") != FORMAT:
        raise PackError(f"unsupported model pack format (this Imai reads format {FORMAT})")
    files = m.get("files")
    if not isinstance(files, dict) or not files:
        raise PackError("manifest lists no files")
    for name, info in files.items():
        _safe_name(name)
        if not isinstance(info, dict) or not isinstance(info.get("sha256"), str) or len(info["sha256"]) != 64:
            raise PackError(f"manifest entry for {name} has no valid sha256")
        if not isinstance(info.get("bytes"), int) or info["bytes"] <= 0:
            raise PackError(f"manifest entry for {name} has no valid size")
    for section, keys in (("classifier", ("file", "input", "size", "mean", "std", "logit_scale")),
                          ("text", ("species", "embeddings"))):
        sec = m.get(section)
        if not isinstance(sec, dict) or any(k not in sec for k in keys):
            raise PackError(f"manifest section '{section}' is incomplete")
    referenced = [m["classifier"]["file"], m["text"]["species"], m["text"]["embeddings"]]
    det = m.get("detector")
    if det:
        if not isinstance(det, dict) or any(k not in det for k in ("file", "input", "size", "layout", "channels")):
            raise PackError("manifest section 'detector' is incomplete")
        if det["layout"] not in ("e2e", "boxes_scores") or det["channels"] not in ("RGB", "BGR"):
            raise PackError("manifest detector layout or channel order not understood")
        referenced.append(det["file"])
    places = m.get("places")
    if places:
        if not isinstance(places, dict) or any(k not in places for k in ("gazetteer", "country_lists", "gbif_keys")):
            raise PackError("manifest section 'places' is incomplete")
        referenced += [places["gazetteer"], places["country_lists"], places["gbif_keys"]]
    for name in referenced:
        if name not in files:
            raise PackError(f"manifest uses {name} but does not list it in files")


Opener = Callable[[str], Any]      # url -> a readable response; injectable for tests


def _open_url(url: str) -> Any:
    if not url.startswith("https://"):
        raise PackError(f"refusing a non-HTTPS download: {url}")
    req = urllib.request.Request(url, headers={"User-Agent": "Imai"})
    return urllib.request.urlopen(req, timeout=60)  # noqa: S310 - scheme checked above


def download(dest: str, base_url: str = DEFAULT_BASE_URL, progress: Progress | None = None,
             cancelled: Cancelled | None = None, opener: Opener = _open_url) -> Pack:
    """Fetch a pack into `dest` (a folder used only for models). Each file is written as name.part, checked
    against the manifest's SHA-256 and only then renamed into place. Files already present and correct are kept."""
    if not base_url.endswith("/"):
        base_url += "/"
    os.makedirs(dest, exist_ok=True)
    with opener(base_url + MANIFEST) as r:
        raw = r.read(1 << 20)
    try:
        manifest = json.loads(raw.decode("utf-8"))
    except ValueError as ex:
        raise PackError(f"model pack manifest is not valid JSON: {ex}") from ex
    validate_manifest(manifest)
    files: dict[str, dict[str, Any]] = manifest["files"]
    total = sum(int(i["bytes"]) for i in files.values())
    done = 0
    for name, info in files.items():
        target = os.path.join(dest, _safe_name(name))
        if os.path.isfile(target) and os.path.getsize(target) == info["bytes"] and sha256_file(target) == info["sha256"]:
            done += int(info["bytes"])
            continue
        part = target + ".part"
        h = hashlib.sha256()
        got = 0
        try:
            with opener(base_url + name) as r, open(part, "wb") as f:
                while True:
                    if cancelled is not None and cancelled():
                        raise PackError("download cancelled")
                    block = r.read(CHUNK)
                    if not block:
                        break
                    got += len(block)
                    if got > int(info["bytes"]):
                        raise PackError(f"{name} is larger than the manifest says")
                    h.update(block)
                    f.write(block)
                    if progress is not None:
                        progress(done + got, total, name)
            if got != int(info["bytes"]) or h.hexdigest() != info["sha256"]:
                raise PackError(f"{name} failed its checksum; nothing was kept")
            os.replace(part, target)
        finally:
            if os.path.exists(part):
                os.remove(part)
        done += got
    tmp = os.path.join(dest, MANIFEST + ".part")
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(manifest, f, indent=1)
    os.replace(tmp, os.path.join(dest, MANIFEST))      # manifest last: a pack is usable only when complete
    return Pack.load(dest)
