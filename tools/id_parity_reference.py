# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Reference answers from Imai 1.x's Python engine (legacy/imai/birdid), for the Rust parity test.

Usage: python tools/id_parity_reference.py <model pack folder> <photo>... > reference.json
Each photo is decoded as Imai 1.x decodes an embedded preview (Pillow, EXIF orientation, at most
3000 pixels) and identified on the CPU with no place. The Rust test
(crates/imai-id/tests/parity.rs) must agree within 1% probability.
"""
from __future__ import annotations

import json
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "legacy"))


def orientation(data: bytes) -> int:
    import io

    from PIL import Image
    with Image.open(io.BytesIO(data)) as im:
        return int(im.getexif().get(274, 1) or 1)


def main() -> None:
    from imai.birdid.engine import EngineConfig
    from imai.birdid.imageprep import decode_jpeg
    from imai.birdid.pack import Pack
    pack = Pack.load(sys.argv[1])
    engine = pack.engine(EngineConfig(crop_padding=0.4), allow_gpu=False)      # Imai 2's context around the subject
    out = []
    for path in sys.argv[2:]:
        with open(path, "rb") as f:
            data = f.read()
        r = engine.identify(decode_jpeg(data, orientation(data)))
        out.append({"path": os.path.abspath(path), "status": r.status, "box": r.box,
                    "guesses": [{"common": g.species.common, "scientific": g.species.scientific,
                                 "probability": g.probability} for g in r.guesses]})
    json.dump(out, sys.stdout, indent=1)


if __name__ == "__main__":
    main()
