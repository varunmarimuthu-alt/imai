# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Generate the Imai logo (SVG) and every icon size: PNG set, Windows .ico,
macOS .icns, Linux hicolor PNGs, installer bitmaps and a banner.
Needs: Pillow, and rsvg-convert (librsvg) on PATH.   python tools/make_icons.py"""
import io
import math
import os
import struct
import subprocess

from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "assets", "icons")
BR = os.path.join(ROOT, "assets", "branding")

NIGHT1, NIGHT2 = "#123247", "#07131c"
AMBER1, AMBER2 = "#ffc463", "#e8731c"
LID = "#f2f6f8"


def blades(cx, cy, r_in, r_out, n=6, twist=38):
    """Aperture blade lines: from pupil-hexagon vertices, tangentially out to the iris."""
    lines = []
    for i in range(n):
        a = math.radians(i * 360 / n - 90)
        x1, y1 = cx + r_in * math.cos(a), cy + r_in * math.sin(a)
        b = a + math.radians(twist + 60)
        x2, y2 = cx + r_out * math.cos(b), cy + r_out * math.sin(b)
        lines.append((x1, y1, x2, y2))
    return lines


def hexagon(cx, cy, r, rot=-90):
    pts = []
    for i in range(6):
        a = math.radians(rot + i * 60)
        pts.append(f"{cx + r * math.cos(a):.1f},{cy + r * math.sin(a):.1f}")
    return " ".join(pts)


def logo_svg(simple=False, bg=True):
    cx, cy = 256, 256
    eye = "M58 256 Q256 60 454 256 Q256 452 58 256 Z"
    lid_top = "M58 256 Q256 60 454 256"
    lid_w, low_w = (34, 22) if simple else (28, 16)
    iris_r = 96 if simple else 90
    parts = ['<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">',
             "<defs>",
             f'<linearGradient id="bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{NIGHT1}"/>'
             f'<stop offset="1" stop-color="{NIGHT2}"/></linearGradient>',
             f'<radialGradient id="iris" cx="0.42" cy="0.38" r="0.75"><stop offset="0" stop-color="{AMBER1}"/>'
             f'<stop offset="1" stop-color="{AMBER2}"/></radialGradient>',
             f'<clipPath id="eye"><path d="{eye}"/></clipPath>',
             "</defs>"]
    if bg:
        parts.append('<rect x="16" y="16" width="480" height="480" rx="108" fill="url(#bg)"/>')
        if not simple:
            # faint horizon line of a wildlife dawn
            parts.append('<rect x="16" y="16" width="480" height="480" rx="108" fill="none" '
                         'stroke="#ffffff" stroke-opacity="0.06" stroke-width="4"/>')
    parts.append(f'<path d="{eye}" fill="#0b1b26"/>')
    parts.append('<g clip-path="url(#eye)">')
    parts.append(f'<circle cx="{cx}" cy="{cy}" r="{iris_r}" fill="url(#iris)"/>')
    if not simple:
        parts.append(f'<circle cx="{cx}" cy="{cy}" r="{iris_r}" fill="none" stroke="#7a3208" stroke-opacity="0.5" stroke-width="5"/>')
        for x1, y1, x2, y2 in blades(cx, cy, 38, iris_r - 3):
            parts.append(f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" '
                         'stroke="#8a3a0a" stroke-opacity="0.55" stroke-width="5" stroke-linecap="round"/>')
        parts.append(f'<polygon points="{hexagon(cx, cy, 40)}" fill="#07131c"/>')
    else:
        parts.append(f'<circle cx="{cx}" cy="{cy}" r="42" fill="#07131c"/>')
    parts.append(f'<circle cx="{cx + 30}" cy="{cy - 34}" r="{18 if simple else 15}" fill="#ffffff" fill-opacity="0.9"/>')
    parts.append("</g>")
    parts.append(f'<path d="{eye}" fill="none" stroke="{LID}" stroke-width="{low_w}" stroke-linejoin="round"/>')
    parts.append(f'<path d="{lid_top}" fill="none" stroke="{LID}" stroke-width="{lid_w}" stroke-linecap="round"/>')
    if not simple:
        # lashes = shutter blink marks
        for ang in (-58, -90, -122):
            a = math.radians(ang)
            x1, y1 = 256 + 168 * math.cos(a) * 0.98, 214 + 120 * math.sin(a)
            x2, y2 = 256 + 200 * math.cos(a) * 0.98, 214 + 150 * math.sin(a)
            parts.append(f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" stroke="{AMBER1}" '
                         'stroke-width="16" stroke-linecap="round"/>')
    parts.append("</svg>")
    return "\n".join(parts)


def banner_svg():
    logo = logo_svg().split("\n", 1)[1].rsplit("</svg>", 1)[0]
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1280 400" width="1280" height="400">
<rect width="1280" height="400" fill="#0c1820"/>
<g transform="translate(70,56) scale(0.56)">{logo}</g>
<text x="420" y="222" font-family="Fira Sans" font-weight="800" font-size="150" fill="#f2f6f8" letter-spacing="2">Imai</text>
<text x="426" y="290" font-family="Fira Sans" font-weight="300" font-size="40" fill="#ffc463">Cull RAW in the blink of an eye</text>
<text x="428" y="338" font-family="Fira Sans" font-size="22" fill="#7f93a3">இமை · eyelid   —   by Varun Marimuthu</text>
</svg>"""


def wizard_svg(w, h):
    logo = logo_svg().split("\n", 1)[1].rsplit("</svg>", 1)[0]
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 164 314" width="{w}" height="{h}">
<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{NIGHT1}"/>
<stop offset="1" stop-color="{NIGHT2}"/></linearGradient></defs>
<rect width="164" height="314" fill="url(#g)"/>
<g transform="translate(22,40) scale(0.234)">{logo}</g>
<text x="82" y="200" text-anchor="middle" font-family="Fira Sans" font-weight="800" font-size="40" fill="#f2f6f8">Imai</text>
<text x="82" y="226" text-anchor="middle" font-family="Fira Sans" font-size="11.5" fill="#ffc463">Cull RAW in the blink</text>
<text x="82" y="241" text-anchor="middle" font-family="Fira Sans" font-size="11.5" fill="#ffc463">of an eye</text>
</svg>""".replace(f'width="{w}"', f'width="{w}"')


def write_text(path, text):
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


def render(svg_text, size, path, height=None):
    args = ["rsvg-convert", "-w", str(size), "-h", str(height or size), "-o", path]
    subprocess.run(args, input=svg_text.encode(), check=True)


def png_bytes(svg_text, size):
    r = subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size)], input=svg_text.encode(),
                       check=True, capture_output=True)
    return r.stdout


def write_icns(path, svg_full):
    # type -> pixel size (PNG payloads are valid for all of these)
    types = [(b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256),
             (b"ic09", 512), (b"ic10", 1024), (b"ic11", 32), (b"ic12", 64), (b"ic13", 256), (b"ic14", 512)]
    chunks = b""
    for t, sz in types:
        data = png_bytes(svg_full, sz)
        chunks += t + struct.pack(">I", len(data) + 8) + data
    with open(path, "wb") as f:
        f.write(b"icns" + struct.pack(">I", len(chunks) + 8) + chunks)


def main():
    os.makedirs(OUT, exist_ok=True)
    os.makedirs(BR, exist_ok=True)
    full, simple = logo_svg(), logo_svg(simple=True)
    write_text(os.path.join(OUT, "imai.svg"), full)
    write_text(os.path.join(OUT, "imai-small.svg"), simple)
    write_text(os.path.join(OUT, "imai-mark.svg"), logo_svg(bg=False))

    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256, 512, 1024]
    imgs = {}
    for s in sizes:
        p = os.path.join(OUT, f"imai-{s}.png")
        render(simple if s <= 32 else full, s, p)
        imgs[s] = Image.open(p).convert("RGBA")

    ico_sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    imgs[256].save(os.path.join(OUT, "imai.ico"), sizes=[(s, s) for s in ico_sizes],
                   append_images=[imgs[s] for s in ico_sizes if s != 256])
    write_icns(os.path.join(OUT, "imai.icns"), full)

    hic = os.path.join(OUT, "hicolor")
    for s in (16, 24, 32, 48, 64, 128, 256, 512):
        d = os.path.join(hic, f"{s}x{s}", "apps")
        os.makedirs(d, exist_ok=True)
        imgs[s].save(os.path.join(d, "imai.png"))
    d = os.path.join(hic, "scalable", "apps")
    os.makedirs(d, exist_ok=True)
    write_text(os.path.join(d, "imai.svg"), full)

    # installer bitmaps (Inno Setup wants 24-bit BMP)
    for w, h, name in ((164, 314, "wizard-164.bmp"), (328, 628, "wizard-328.bmp")):
        buf = subprocess.run(["rsvg-convert", "-w", str(w), "-h", str(h)], input=wizard_svg(w, h).encode(),
                             check=True, capture_output=True).stdout
        Image.open(io.BytesIO(buf)).convert("RGB").save(os.path.join(BR, name))
    for s, name in ((55, "wizard-small-55.bmp"), (110, "wizard-small-110.bmp")):
        im = Image.new("RGB", (s, s), (255, 255, 255))
        ic = Image.open(io.BytesIO(png_bytes(full, s))).convert("RGBA")
        im.paste(ic, (0, 0), ic)
        im.save(os.path.join(BR, name))

    b = banner_svg()
    write_text(os.path.join(BR, "banner.svg"), b)
    render(b, 1280, os.path.join(BR, "banner.png"), 400)
    print("icons written to", OUT)


if __name__ == "__main__":
    main()
