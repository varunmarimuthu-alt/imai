# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Export MegaDetector v5a to ONNX for Imai. Run by tools/snapshot_sources.py, so the pack build itself needs
neither YOLOv5 nor the original checkpoint.

The checkpoint is the MegaDetector project's own release, checked by SHA-256 before it is opened (a PyTorch
checkpoint can run code when loaded, so only that exact file is ever loaded). The model code is YOLOv5 v7.0
(GPL-3.0). The export takes one 640 px letterboxed picture and gives `boxes` [1, K, 4] (x1 y1 x2 y2, input
pixels) and `scores` [1, K, 3] (animal, person, vehicle); overlapping boxes are removed by Imai. Weights are
stored as float16 and widened when loaded, which halves the file and leaves the arithmetic float32.
"""
from __future__ import annotations

import argparse
import hashlib
import os
import sys

import numpy as np

SIZE = 640
CHECKPOINT_URL = "https://github.com/agentmorris/MegaDetector/releases/download/v5.0/md_v5a.0.0.pt"
CHECKPOINT_SHA256 = "94e88fe97c8050f2e3d0cc4cb4f64729d639d74312dcbe2f74f8eecd3b01b276"
YOLOV5_URL = "https://github.com/ultralytics/yolov5"
YOLOV5_COMMIT = "915bbf294bb74c859f0b41f1c23bc395014ea679"          # v7.0
CLASSES = ["animal", "person", "vehicle"]


def sha256(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def half_weights(path: str) -> None:
    """Store large weights as float16, each followed by a cast back to float32."""
    import onnx
    from onnx import TensorProto, helper, numpy_helper
    m = onnx.load(path)
    casts = []
    for t in m.graph.initializer:
        if t.data_type != TensorProto.FLOAT or np.prod(t.dims) < 1024:
            continue
        a = numpy_helper.to_array(t)
        if np.abs(a).max() > 65000:
            continue
        name = t.name
        half = numpy_helper.from_array(a.astype(np.float16), name + "_fp16")
        t.CopyFrom(half)
        casts.append(helper.make_node("Cast", [name + "_fp16"], [name], name=f"widen_{len(casts)}", to=TensorProto.FLOAT))
    nodes = list(m.graph.node)
    del m.graph.node[:]
    m.graph.node.extend(casts + nodes)
    onnx.checker.check_model(m)
    onnx.save(m, path)


def export(checkpoint: str, yolov5: str, out: str) -> None:
    if sha256(checkpoint) != CHECKPOINT_SHA256:
        raise SystemExit("md_v5a.0.0.pt is not the released file; refusing to open it")
    sys.path.insert(0, yolov5)
    import torch
    model = torch.load(checkpoint, map_location="cpu", weights_only=False)
    model = (model.get("ema") or model["model"]).float().eval()
    if list(model.names.values() if isinstance(model.names, dict) else model.names) != CLASSES:
        raise SystemExit(f"unexpected classes {model.names}")
    for layer in model.modules():
        if type(layer).__name__ == "Upsample" and not hasattr(layer, "recompute_scale_factor"):
            layer.recompute_scale_factor = None
        if type(layer).__name__ == "Detect":
            layer.export = False
            layer.dynamic = False
            layer.inplace = False

    class Boxes(torch.nn.Module):
        def __init__(self, inner: torch.nn.Module) -> None:
            super().__init__()
            self.inner = inner

        def forward(self, images):  # noqa: ANN001, ANN201
            p = self.inner(images)[0]
            centre, half = p[..., :2], p[..., 2:4] / 2
            return torch.cat((centre - half, centre + half), -1), p[..., 4:5] * p[..., 5:]

    net = Boxes(model).eval()
    sample = torch.rand(1, 3, SIZE, SIZE, generator=torch.Generator().manual_seed(1))
    with torch.no_grad():
        net(sample)                                                # builds the anchor grid for this size
        want = [t.numpy() for t in net(sample)]
        torch.onnx.export(net, (sample,), out + ".part", input_names=["images"], output_names=["boxes", "scores"],
                          opset_version=17, do_constant_folding=True, dynamo=False)
    half_weights(out + ".part")
    import onnxruntime as ort
    got = ort.InferenceSession(out + ".part", providers=["CPUExecutionProvider"]).run(None, {"images": sample.numpy()})
    off = [float(np.abs(a - b).max()) for a, b in zip(want, got, strict=True)]
    print(f"exported {os.path.getsize(out + '.part') / 1e6:.0f} MB; boxes within {off[0]:.3f} px, scores within {off[1]:.5f}")
    if off[0] > 2.0 or off[1] > 0.01:
        raise SystemExit("the exported detector does not match the original")
    os.replace(out + ".part", out)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--checkpoint", required=True)
    ap.add_argument("--yolov5", required=True, help="a checkout of YOLOv5 v7.0")
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    export(a.checkpoint, a.yolov5, a.out)
