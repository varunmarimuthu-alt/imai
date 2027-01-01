# SPDX-FileCopyrightText: 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later
"""Gives the image encoder a second output, for finding an animal's head.

  python tools/add_patches.py image_encoder.onnx out.onnx

"patches" holds what the encoder sees in each of the 16 x 16 fields of the picture after block 14 of
its 24 ([1, 257, 1024]: the whole picture first, then the fields, row by row). Imai's head finder
(crates/imai-id/src/head.rs) reads it. The first output, the picture's embedding, stays as it was.
"""
import sys

BLOCK = 14
NAME = "patches"


def add_patches(path: str, out: str) -> None:
    import onnx

    model = onnx.load(path)
    graph = model.graph
    if any(o.name == NAME for o in graph.output):
        raise SystemExit(f"{path} already has the output {NAME}")
    inner = f"/visual/transformer/resblocks.{BLOCK}/Add_1_output_0"
    if not any(inner in n.output for n in graph.node):
        raise SystemExit(f"{path} has no block {BLOCK} under the expected name")
    at = next(i for i, n in enumerate(graph.node) if inner in n.output)
    graph.node.insert(at + 1, onnx.helper.make_node("Identity", [inner], [NAME], name=NAME))
    graph.output.append(onnx.helper.make_tensor_value_info(NAME, onnx.TensorProto.FLOAT, None))
    onnx.save(model, out)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    add_patches(sys.argv[1], sys.argv[2])
