# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""How small can the search model be made without changing its answers? Prints numbers only.

  python tools/research/try_small.py <photos> <clip model>
"""
from __future__ import annotations

import glob
import os
import sys
import time

import numpy as np
import onnx
import onnxruntime as ort
import open_clip
import torch
from onnx import helper, numpy_helper
from onnxruntime.quantization import QuantType, quantize_dynamic

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from build_search_model import ARCH, OPSET, Image, Text, whole  # noqa: E402


def weights_only(src: str, out: str) -> None:
    """Large weights as 8-bit numbers with a scale for each row, turned back when the model is loaded."""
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
    del m.graph.initializer[:]
    m.graph.initializer.extend(keep)
    old = list(m.graph.node)
    del m.graph.node[:]
    m.graph.node.extend(nodes + old)
    onnx.save(m, out)


def main() -> None:
    files = sorted(glob.glob(os.path.join(sys.argv[1], "*", "*.jpg")))[::9]
    torch.backends.mha.set_fastpath_enabled(False)
    clip = open_clip.create_model(ARCH, pretrained=sys.argv[2]).eval()
    x = np.stack([whole(f) for f in files])
    said = ["a bird in flight", "two elephants", "a kingfisher with a fish", "a tiger in the forest", "a monkey with its baby",
            "a bird at sunset", "deer fighting", "an owl at night"]
    t = open_clip.get_tokenizer(ARCH)([f"a photo of {s}" for s in said]).to(torch.float32).numpy()
    for net, data, name in ((Image(clip), x, "image"), (Text(clip), t, "text")):
        with torch.no_grad():
            want = np.concatenate([torch.nn.functional.normalize(net(torch.tensor(d[None])), dim=-1).numpy() for d in data])
            torch.onnx.export(net, (torch.tensor(data[:1]),), "full.onnx", input_names=[name], output_names=["numbers"],
                              opset_version=OPSET, do_constant_folding=True, dynamo=False)
        ops = ["MatMul", "Gemm", "Gather"]
        quantize_dynamic("full.onnx", "tensor.onnx", weight_type=QuantType.QInt8, op_types_to_quantize=ops)
        quantize_dynamic("full.onnx", "channel.onnx", weight_type=QuantType.QInt8, op_types_to_quantize=ops, per_channel=True)
        quantize_dynamic("full.onnx", "reduced.onnx", weight_type=QuantType.QInt8, op_types_to_quantize=ops, per_channel=True,
                         reduce_range=True)
        weights_only("full.onnx", "weights.onnx")
        for v in ("full", "tensor", "channel", "reduced", "weights"):
            s = ort.InferenceSession(v + ".onnx", providers=["CPUExecutionProvider"])
            began = time.time()
            got = np.concatenate([s.run(None, {name: d[None]})[0] for d in data])
            ms = (time.time() - began) * 1000 / len(data)
            got /= np.linalg.norm(got, axis=1, keepdims=True)
            like = (got * want).sum(1)
            print(f"{name} {v}: {os.path.getsize(v + '.onnx') / 1e6:.0f} MB, {ms:.0f} ms, alike {like.mean():.4f}, least "
                  f"{like.min():.4f}", flush=True)


if __name__ == "__main__":
    main()
