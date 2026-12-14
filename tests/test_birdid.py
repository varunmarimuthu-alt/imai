# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Bird-ID engine logic, with tiny fake models in place of the ONNX files."""
import hashlib
import io
import json
import os

import numpy as np
import pytest
from conftest import write

from imai.birdid import burst, pack
from imai.birdid.classifier import Classifier
from imai.birdid.detector import DetectorSpec, detect, nms
from imai.birdid.engine import Engine, EngineConfig
from imai.birdid.imageprep import clip_input, crop, letterbox, square_around
from imai.birdid.taxonomy import Species, Taxonomy, normalise

SPECIES = [Species("redbir1", "Red Bird", "Rubra avis", "Passeriformes", "Avidae"),
           Species("grebir1", "Green Bird", "Viridis avis"),
           Species("blubir1", "Blue Bird", "Caerulea avis"),
           Species("ormaro1", "Oriental Magpie-Robin", "Copsychus saularis")]
MEAN, STD = (0.5, 0.5, 0.5), (0.25, 0.25, 0.25)


def photo(w=400, h=300, bird=(150, 100, 250, 200), colour=(220, 20, 20)):
    img = np.full((h, w, 3), 128, dtype=np.uint8)
    x1, y1, x2, y2 = bird
    img[y1:y2, x1:x2] = colour
    return img


def colour_encoder(x):
    """Fake image encoder: the embedding is the crop's mean colour (undoing the normalisation), minus grey."""
    rgb = x * np.asarray(STD, dtype=np.float32)[None, :, None, None] + np.asarray(MEAN, dtype=np.float32)[None, :, None, None]
    return {"embeddings": rgb.mean(axis=(2, 3)) - 0.5}


TEXT = np.array([[1, -1, -1], [-1, 1, -1], [-1, -1, 1], [0.2, 0.2, 0.2]], dtype=np.float16)


def fake_detector(box_in_input, score=0.9):
    """An end-to-end detector: [1, K, 6] rows of x1 y1 x2 y2 score class, padded with empty rows."""
    def run(x):
        assert x.shape == (1, 3, 640, 640) and x.dtype == np.float32
        rows = np.zeros((1, 5, 6), dtype=np.float32)
        rows[0, 0] = [*box_in_input, score, 0]
        rows[0, 1] = [0, 0, 600, 600, 0.95, 1]                     # a confident "person": must be ignored
        return {"output0": rows}
    return run


def letterboxed(box, w, h, size=640):
    s = size / max(w, h)
    px, py = (size - round(w * s)) // 2, (size - round(h * s)) // 2
    return [box[0] * s + px, box[1] * s + py, box[2] * s + px, box[3] * s + py]


def engine(detector=None, **cfg):
    clf = Classifier(colour_encoder, TEXT, 32, MEAN, STD, logit_scale=50.0)
    return Engine(Taxonomy(SPECIES), clf, detector, EngineConfig(**cfg))


# ---------------------------------------------------------------- taxonomy
def test_taxonomy_matching():
    t = Taxonomy(SPECIES)
    assert normalise("Oriental  Magpie-Robin!") == "oriental magpie robin"
    for name in ("Oriental Magpie-Robin", "oriental magpie robin", "Oriental Magpierobin", "ormaro1",
                 "Copsychus saularis"):
        assert t.find(name) == 3, name
    assert t.find("Purple Bird") is None
    assert t.search("bird")[:3] == [0, 2, 1]            # shortest matching names first
    assert t.search("magpie rob") == [3]
    assert t.search("  ") == []


def test_taxonomy_csv(tmp_path):
    p = tmp_path / "species.csv"
    p.write_text("code,common,scientific,order,family\nredbir1,Red Bird,Rubra avis,P,A\n", encoding="utf-8")
    assert Taxonomy.from_csv(str(p)).species[0].common == "Red Bird"
    p.write_text("code,name\nx,y\n", encoding="utf-8")
    with pytest.raises(ValueError):
        Taxonomy.from_csv(str(p))


# ---------------------------------------------------------------- images and detection
def test_letterbox_and_square():
    x, scale, (px, py) = letterbox(photo(), 640)
    assert x.shape == (1, 3, 640, 640) and x.dtype == np.float32 and x.min() >= 0 and x.max() <= 1
    assert scale == pytest.approx(1.6) and px == 0 and py == 80
    for box in [(0, 0, 10, 10), (390, 290, 400, 300), (100, 50, 300, 250), (-50, -50, 900, 900)]:
        x1, y1, x2, y2 = square_around(box, 400, 300, pad=0.2)
        assert x1 >= 0 and y1 >= 0 and x2 <= 400 + 1e-6 and y2 <= 300 + 1e-6
        assert x2 - x1 == pytest.approx(y2 - y1)
    assert crop(photo(), (-10, -10, 5, 5)).shape[:2] == (5, 5)


def test_clip_input_shape_and_normalisation():
    a = clip_input([np.full((50, 80, 3), 128, np.uint8)], 32, MEAN, STD)
    assert a.shape == (1, 3, 32, 32) and abs(float(a.mean()) - (128 / 255 - 0.5) / 0.25) < 1e-3


def test_nms_keeps_best_of_overlaps():
    boxes = np.array([[0, 0, 10, 10], [1, 1, 11, 11], [50, 50, 60, 60]], dtype=np.float32)
    assert nms(boxes, np.array([0.5, 0.9, 0.7], dtype=np.float32), 0.5) == [1, 2]


def test_detect_maps_back_to_photo_pixels():
    img = photo()
    spec = DetectorSpec()
    dets = detect(fake_detector(letterboxed((150, 100, 250, 200), 400, 300)), img, spec)
    assert len(dets) == 1
    assert dets[0].box == pytest.approx((150, 100, 250, 200), abs=0.01)
    assert detect(fake_detector([0, 0, 50, 50], score=0.05), img, spec) == []      # below threshold


def test_detect_boxes_scores_layout_and_bgr():
    img = photo(colour=(255, 0, 0))
    seen = {}

    def run(x):
        seen["blue_first"] = float(x[0, 2, 320, 320])                      # channel 2 is R when BGR
        b1, b2 = letterboxed((150, 100, 250, 200), 400, 300), letterboxed((152, 102, 250, 200), 400, 300)
        return {"boxes": np.array([[b1, b2]], dtype=np.float32),
                "scores": np.array([[[0.9, 0, 0], [0.8, 0, 0]]], dtype=np.float32)}
    dets = detect(run, img, DetectorSpec(layout="boxes_scores", channels="BGR"))
    assert len(dets) == 1 and seen["blue_first"] == pytest.approx(1.0)       # overlap removed, channels swapped


# ---------------------------------------------------------------- engine
def test_engine_identifies_detected_bird():
    img = photo(colour=(230, 10, 10))
    r = engine(fake_detector(letterboxed((150, 100, 250, 200), 400, 300))).identify(img)
    assert r.status == "identified" and r.found_by == "detector" and r.birds_in_frame == 1
    assert r.best is not None and r.best.species.code == "redbir1" and r.best.probability > 0.9
    assert len(r.guesses) == 3 and abs(sum(g.probability for g in r.guesses) - 1) < 0.05


def test_engine_respects_place_list():
    img = photo(colour=(230, 10, 10))
    r = engine(fake_detector(letterboxed((150, 100, 250, 200), 400, 300))).identify(img, allowed=np.array([1, 2]))
    assert {g.species.code for g in r.guesses} <= {"grebir1", "blubir1"}


def test_engine_focus_point_fallback_and_no_bird():
    img = photo(colour=(10, 10, 230))
    r = engine(detector=None).identify(img, focus=(0.5, 0.5))
    assert r.status == "check" and r.found_by == "focus point" and r.best.species.code == "blubir1"
    assert engine(detector=None).identify(img).status == "no_bird"
    assert engine(detector=None, focus_fallback=False).identify(img, focus=(0.5, 0.5)).status == "no_bird"


def test_engine_prefers_bird_under_focus_point():
    img = photo(w=600, h=300, bird=(20, 100, 120, 200), colour=(230, 10, 10))
    img[100:200, 450:550] = (10, 230, 10)                       # a second, green bird on the right

    def two_birds(x):
        b1, b2 = letterboxed((20, 100, 120, 200), 600, 300), letterboxed((450, 100, 550, 200), 600, 300)
        return {"output0": np.array([[[*b1, 0.9, 0], [*b2, 0.6, 0]]], dtype=np.float32)}

    e = engine(two_birds)
    assert e.identify(img).best.species.code == "redbir1"                       # most confident
    assert e.identify(img, focus=(500 / 600, 0.5)).best.species.code == "grebir1"  # the one in focus
    assert e.identify(img).birds_in_frame == 2


def test_engine_unsure_goes_to_check():
    img = photo(colour=(150, 150, 20))                           # as red as it is green: no clear winner
    r = engine(fake_detector(letterboxed((150, 100, 250, 200), 400, 300))).identify(img)
    assert r.status == "check"


def test_engine_rejects_mismatched_pack():
    with pytest.raises(ValueError):
        Engine(Taxonomy(SPECIES[:2]), Classifier(colour_encoder, TEXT, 32, MEAN, STD, 50.0), None)


# ---------------------------------------------------------------- bursts
def test_burst_representatives():
    groups = [["a", "b", "c"], ["d"], ["e", "f"]]
    sharp = {"a": 10.0, "b": 30.0, "c": None, "d": None, "e": 5.0, "f": 6.0}
    reps = burst.representatives(groups, picks={"a", "b", "c", "d", "e"}, sharpness=sharp)
    assert reps == {"b": ["a", "b", "c"], "d": ["d"], "e": ["e"]}     # f is not a pick


# ---------------------------------------------------------------- model pack
def make_pack_files():
    files = {"enc.onnx": b"E" * 3000, "species.csv": b"code,common,scientific\nx,X,Y\n", "text.npy": b"T" * 100}
    manifest = {"format": 1, "version": "test",
                "classifier": {"file": "enc.onnx", "input": "pixel_values", "size": 224, "mean": [0, 0, 0],
                               "std": [1, 1, 1], "logit_scale": 100},
                "text": {"species": "species.csv", "embeddings": "text.npy"},
                "files": {n: {"sha256": hashlib.sha256(d).hexdigest(), "bytes": len(d)} for n, d in files.items()}}
    return files, manifest


def opener_for(files, manifest, tamper=None):
    served = dict(files)
    served[pack.MANIFEST] = json.dumps(manifest).encode()
    if tamper:
        served.update(tamper)
    calls = []

    def open_(url):
        assert url.startswith("https://example.test/pack/")
        name = url.rsplit("/", 1)[1]
        calls.append(name)
        return io.BytesIO(served[name])
    open_.calls = calls
    return open_


def test_download_verifies_and_resumes(tmp_path):
    files, manifest = make_pack_files()
    dest = str(tmp_path / "models")
    seen = []
    p = pack.download(dest, "https://example.test/pack", progress=lambda d, t, n: seen.append((d, t)),
                      opener=opener_for(files, manifest))
    assert p.version == "test" and sorted(os.listdir(dest)) == ["enc.onnx", "manifest.json", "species.csv", "text.npy"]
    assert seen[-1][0] == seen[-1][1] == sum(len(d) for d in files.values())
    again = opener_for(files, manifest)
    pack.download(dest, "https://example.test/pack/", opener=again)
    assert again.calls == [pack.MANIFEST]                      # nothing re-downloaded
    pack.Pack.load(dest, verify_hashes=True)


def test_download_rejects_bad_files(tmp_path):
    files, manifest = make_pack_files()
    dest = str(tmp_path / "models")
    with pytest.raises(pack.PackError, match="checksum"):
        pack.download(dest, "https://example.test/pack/", opener=opener_for(files, manifest,
                                                                            {"text.npy": b"X" * 100}))
    assert not os.path.exists(os.path.join(dest, "text.npy"))
    assert not os.path.exists(os.path.join(dest, pack.MANIFEST))          # incomplete pack is never usable
    assert not [f for f in os.listdir(dest) if f.endswith(".part")]
    with pytest.raises(pack.PackError, match="larger"):
        pack.download(str(tmp_path / "m2"), "https://example.test/pack/", opener=opener_for(files, manifest,
                                                                            {"enc.onnx": b"E" * 4000}))
    with pytest.raises(pack.PackError, match="cancelled"):
        pack.download(str(tmp_path / "m3"), "https://example.test/pack/", cancelled=lambda: True,
                      opener=opener_for(files, manifest))


@pytest.mark.parametrize("name", ["../evil.onnx", "sub/x.onnx", "..", "C:\\x.onnx", ""])
def test_manifest_rejects_unsafe_names(name):
    files, manifest = make_pack_files()
    manifest["files"][name] = {"sha256": "0" * 64, "bytes": 1}
    with pytest.raises(pack.PackError):
        pack.validate_manifest(manifest)


def test_manifest_rejects_missing_parts_and_http():
    _files, manifest = make_pack_files()
    del manifest["files"]["text.npy"]
    with pytest.raises(pack.PackError):
        pack.validate_manifest(manifest)
    with pytest.raises(pack.PackError, match="HTTPS"):
        pack._open_url("http://example.test/manifest.json")


def test_pack_load_detects_damage(tmp_path):
    files, manifest = make_pack_files()
    d = str(tmp_path)
    for n, data in files.items():
        write(os.path.join(d, n), data)
    write(os.path.join(d, pack.MANIFEST), json.dumps(manifest))
    pack.Pack.load(d, verify_hashes=True)
    write(os.path.join(d, "enc.onnx"), b"F" * 3000)
    pack.Pack.load(d)                                                     # same size: quick check passes
    with pytest.raises(pack.PackError, match="damaged"):
        pack.Pack.load(d, verify_hashes=True)
    os.remove(os.path.join(d, "enc.onnx"))
    with pytest.raises(pack.PackError, match="missing"):
        pack.Pack.load(d)


# ---------------------------------------------------------------- reading a RAW
def test_photo_load_reads_preview_and_focus(tmp_path):
    from test_rawfile import build_fake_nef

    from imai.birdid import photo as photo_mod
    p = str(tmp_path / "DSC_0001.NEF")
    write(p, build_fake_nef("2026:12:08 07:00:01", "00", seed=1))
    before = os.path.getmtime(p), os.path.getsize(p)
    ph = photo_mod.load(p)
    assert ph.pixels.ndim == 3 and ph.pixels.shape[2] == 3 and ph.taken.startswith("2026:12:08")
    assert ph.focus is not None and 0 <= ph.focus[0] <= 1 and 0 <= ph.focus[1] <= 1
    assert (os.path.getmtime(p), os.path.getsize(p)) == before
