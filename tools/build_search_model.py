# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Build the model that searches photos by words and tells what an animal does. Runs in CI (installer.yml).

  python tools/build_search_model.py --fetch --work clip --out search

It is OpenCLIP's ViT-B/32 trained on DataComp-1B (LAION, MIT), pinned below by revision and checksum, in two
ONNX files with 8-bit weights: one for photos, one for sentences. What animals do is told from the photo's
numbers with the weights in tools/behaviour.json (made by tools/train_behaviour.py).
The result is imai-id's `models/search` folder: image.onnx, text.onnx and search.json.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import urllib.request

import numpy as np
import torch

HERE = os.path.dirname(os.path.abspath(__file__))
ARCH = "ViT-B-32"
REPO = "laion/CLIP-ViT-B-32-DataComp.XL-s13B-b90K"
REVISION = "f0e2ffa09cbadab3db6a261ec1ec56407ce42912"
FILE = "open_clip_model.safetensors"
SHA256 = "3c00043509d2e3f35ec62bd85a643a393883dcda624d8208d034cc390c708297"
URL = f"https://huggingface.co/{REPO}/resolve/{REVISION}/{FILE}"
SIZE, DIMS, PIECES = 224, 512, 77
OPSET = 17


def sha256(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def fetch(path: str) -> None:
    if not os.path.exists(path):
        req = urllib.request.Request(URL, headers={"User-Agent": "Imai build (github.com/varunmarimuthu-alt/imai)"})
        with urllib.request.urlopen(req, timeout=120) as r, open(path + ".part", "wb") as f:
            while b := r.read(1 << 20):
                f.write(b)
        os.replace(path + ".part", path)


class Image(torch.nn.Module):
    def __init__(self, clip):
        super().__init__()
        self.clip = clip

    def forward(self, image):
        return self.clip.encode_image(image)


class Text(torch.nn.Module):
    """Takes its pieces as floats, like every other input of imai-id."""

    def __init__(self, clip):
        super().__init__()
        self.clip = clip

    def forward(self, text):
        return self.clip.encode_text(text.to(torch.int64))


def small_weights(src: str, out: str) -> None:
    """Store large weights as 8-bit numbers with a scale for each row; they are turned back when the model is
    loaded. A quarter of the size, and the answers stay (0.9993 alike at least). Calculating in 8 bits as well
    would be twice as fast, but changed what sentences mean (0.89)."""
    import onnx
    from onnx import helper, numpy_helper
    m = onnx.load(src)
    keep, nodes = [], []
    for t in m.graph.initializer:
        v = numpy_helper.to_array(t)
        if v.dtype != np.float32 or v.ndim != 2 or v.size < 10_000:
            keep.append(t)
            continue
        axis = 1 if v.shape[0] <= v.shape[1] * 4 else 0
        scale = np.maximum(np.abs(v).max(axis=1 - axis), 1e-9) / 127
        q = np.round(v / (scale[None, :] if axis == 1 else scale[:, None])).clip(-127, 127).astype(np.int8)
        keep += [numpy_helper.from_array(q, t.name + "_q"), numpy_helper.from_array(scale.astype(np.float32), t.name + "_s")]
        nodes.append(helper.make_node("DequantizeLinear", [t.name + "_q", t.name + "_s"], [t.name], axis=axis))
    old = list(m.graph.node)
    del m.graph.initializer[:], m.graph.node[:]
    m.graph.initializer.extend(keep)
    m.graph.node.extend(nodes + old)
    onnx.checker.check_model(m)
    onnx.save(m, out)


def export(net, sample, name: str, out: str) -> None:
    full = out + ".full"
    torch.onnx.export(net, (sample,), full, input_names=[name], output_names=["numbers"],
                      opset_version=OPSET, do_constant_folding=True, dynamo=False)
    small_weights(full, out)
    os.remove(full)


def run(path: str, name: str, x: np.ndarray) -> np.ndarray:
    import onnxruntime as ort
    v = ort.InferenceSession(path, providers=["CPUExecutionProvider"]).run(None, {name: x})[0]
    return v / np.linalg.norm(v, axis=-1, keepdims=True)


def build(clip, tokenize, out: str, model_id: str, doing: dict, least: float) -> None:
    os.makedirs(out, exist_ok=True)
    rng = np.random.default_rng(0)
    # Something with shapes in it rather than noise.
    rough = torch.tensor(rng.normal(size=(1, 3, 9, 9)), dtype=torch.float32)
    image = torch.nn.functional.interpolate(rough, size=(SIZE, SIZE), mode="bicubic")
    text = tokenize(["a photo of a kingfisher in flight"]).to(torch.float32)
    for net, sample, name in ((Image(clip), image, "image"), (Text(clip), text, "text")):
        path = os.path.join(out, name + ".onnx")
        with torch.no_grad():
            want = torch.nn.functional.normalize(net(sample), dim=-1).numpy()
            export(net, sample, name, path)
        like = float((want * run(path, name, sample.numpy())).sum())
        print(f"{name}.onnx: {os.path.getsize(path) / 1e6:.0f} MB, alike to the original: {like:.4f}")
        if want.shape != (1, DIMS) or like < least:
            raise SystemExit(f"the exported {name} model does not match the original")
    import open_clip
    with open(os.path.join(out, "search.json"), "w", encoding="utf-8") as f:
        json.dump({"id": model_id, "size": SIZE, "mean": open_clip.OPENAI_DATASET_MEAN,
                   "std": open_clip.OPENAI_DATASET_STD, "source": URL, "licence": "MIT (LAION, OpenCLIP)",
                   "doing": doing}, f)


def whole(photo: str) -> np.ndarray:
    """A photo as the model's input, whole and squeezed into a square, as imai-id prepares it (search.rs)."""
    import open_clip
    from PIL import Image as Pil
    img = Pil.open(photo).convert("RGB")
    x = np.asarray(img.resize((SIZE, SIZE), Pil.Resampling.BICUBIC), np.float32) / 255
    x = (x - open_clip.OPENAI_DATASET_MEAN) / open_clip.OPENAI_DATASET_STD
    return x.astype(np.float32).transpose(2, 0, 1)


def alike(clip, tokenize, photo: str, words: str) -> float:
    """How well a photo fits the words by the original model."""
    with torch.no_grad():
        a = clip.encode_image(torch.tensor(whole(photo))[None])
        b = clip.encode_text(tokenize([f"a photo of {words}"]))
    return float(torch.nn.functional.cosine_similarity(a, b))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True, help="where the original is, or is put with --fetch")
    ap.add_argument("--fetch", action="store_true")
    ap.add_argument("--out", required=True)
    ap.add_argument("--expect", nargs=2, metavar=("PHOTO", "WORDS"), action="append", default=[],
                    help="also print what the original model says, to compare imai-cli search with")
    a = ap.parse_args()
    os.makedirs(a.work, exist_ok=True)
    path = os.path.join(a.work, FILE)
    if a.fetch:
        fetch(path)
    got = sha256(path)
    if got != SHA256:
        raise SystemExit(f"{FILE} is {got}, not {SHA256}")
    import open_clip
    torch.backends.mha.set_fastpath_enabled(False)
    clip = open_clip.create_model(ARCH, pretrained=path).eval()
    with open(os.path.join(HERE, "behaviour.json"), encoding="utf-8") as f:
        doing = json.load(f)["doing"]
    build(clip, open_clip.get_tokenizer(ARCH), a.out, f"{ARCH}-{SHA256[:12]}-int8", doing, 0.995)
    for photo, words in a.expect:
        print(f"{alike(clip, open_clip.get_tokenizer(ARCH), photo, words):.3f}  {photo}  {words}")


if __name__ == "__main__":
    main()
