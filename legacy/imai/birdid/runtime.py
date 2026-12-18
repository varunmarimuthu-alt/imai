# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Model execution. The engine talks to models only through `Runner`, so tests can use plain functions."""
from __future__ import annotations

from typing import Any, Protocol

import numpy as np
import numpy.typing as npt

# Hardware first, CPU last: DirectML on Windows (any GPU), Core ML on Macs, then CPU everywhere.
PREFERRED_PROVIDERS = ("DmlExecutionProvider", "CoreMLExecutionProvider", "CPUExecutionProvider")


class Runner(Protocol):
    def __call__(self, inputs: npt.NDArray[np.float32]) -> dict[str, npt.NDArray[Any]]: ...


def onnx_available() -> bool:
    try:
        import onnxruntime  # noqa: F401
    except Exception:
        return False
    return True


def choose_providers(available: list[str], allow_gpu: bool = True) -> list[str]:
    wanted = PREFERRED_PROVIDERS if allow_gpu else ("CPUExecutionProvider",)
    chosen = [p for p in wanted if p in available]
    return chosen or ["CPUExecutionProvider"]


class OnnxRunner:
    """One ONNX model with a single image input. Returns all outputs by name."""

    def __init__(self, path: str, input_name: str, allow_gpu: bool = True, threads: int = 0):
        import onnxruntime as ort
        opts = ort.SessionOptions()
        if threads:
            opts.intra_op_num_threads = threads
        providers = choose_providers(ort.get_available_providers(), allow_gpu)
        try:
            self.session = ort.InferenceSession(path, sess_options=opts, providers=providers)
        except Exception:
            if providers == ["CPUExecutionProvider"]:
                raise
            # a GPU provider can fail on some drivers: fall back to CPU rather than give up
            self.session = ort.InferenceSession(path, sess_options=opts, providers=["CPUExecutionProvider"])
        names = [i.name for i in self.session.get_inputs()]
        if input_name not in names:
            raise ValueError(f"{path}: expected input '{input_name}', model has {names}")
        self.input_name = input_name
        self.output_names = [o.name for o in self.session.get_outputs()]
        self.providers: list[str] = list(self.session.get_providers())

    def __call__(self, inputs: npt.NDArray[np.float32]) -> dict[str, npt.NDArray[Any]]:
        outs = self.session.run(None, {self.input_name: inputs})
        return {n: np.asarray(o) for n, o in zip(self.output_names, outs, strict=True)}
