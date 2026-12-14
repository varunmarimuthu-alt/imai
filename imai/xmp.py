# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Star ratings and colour labels as XMP sidecars (read by Lightroom, Bridge,
Capture One, darktable...). Imai only writes sidecars inside the output folder."""
from __future__ import annotations

import os
import re

LABELS = {6: "Red", 7: "Yellow", 8: "Green", 9: "Blue"}
LABEL_COLORS = {"Red": "#d9473f", "Yellow": "#e3c23a", "Green": "#2fae66", "Blue": "#3f7fd9"}

_TEMPLATE = """<?xpacket begin="﻿" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Imai">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmp:Rating="{rating}"{label}/>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>
"""


def render(rating, label):
    lab = f'\n    xmp:Label="{label}"' if label else ""
    return _TEMPLATE.format(rating=int(rating or 0), label=lab)


def patch(text, rating, label):
    """Set xmp:Rating / xmp:Label in existing XMP text. Returns None if it can't."""
    if "<rdf:Description" not in text:
        return None
    for key, val in (("Rating", str(int(rating or 0))), ("Label", label or "")):
        el = re.compile(rf"<xmp:{key}>.*?</xmp:{key}>", re.S)
        at = re.compile(rf'\s*xmp:{key}="[^"]*"')
        if not val:
            text = el.sub("", text)
            text = at.sub("", text)
        elif el.search(text):
            text = el.sub(f"<xmp:{key}>{val}</xmp:{key}>", text, count=1)
        elif at.search(text):
            text = at.sub(f' xmp:{key}="{val}"', text, count=1)
        else:
            text = text.replace("<rdf:Description", f'<rdf:Description xmp:{key}="{val}"', 1)
    if "xmlns:xmp=" not in text:
        text = text.replace("<rdf:Description", '<rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/"', 1)
    return text


def write(path, rating, label):
    text = None
    if os.path.exists(path):
        try:
            with open(path, encoding="utf-8", errors="replace") as f:
                text = patch(f.read(), rating, label)
        except OSError:
            text = None
    if text is None:
        text = render(rating, label)
    tmp = path + ".imai-part"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(text)
    os.replace(tmp, path)
