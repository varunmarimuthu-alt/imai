![Imai](assets/branding/banner.png)

# Imai — cull RAW in the blink of an eye

**Imai** (இமை, Tamil for *eyelid*) is a fast, free RAW photo culling app for Windows, macOS
and Linux, built for wildlife and bird photographers who shoot long bursts.

Open a folder or card, press **P** to keep a frame and **X** to reject it. Imai copies each
frame into a *Picks* or *Rejects* folder and moves on to the next. Your original files are never
touched.

**[⬇ Download the latest release](https://github.com/varunmarimuthu-alt/imai/releases/latest)**

---

## Why Imai

- **Fast.** No RAW processing is needed to look at a photo: Imai shows the full-size JPEG the
  camera embeds in every RAW, decodes it at screen size first, and preloads the next frames.
- **Safe.** Decisions are *copies*. The input folder or card is only ever read, and every write is
  checked to land inside the output folder you chose.
- **Made for bursts.** Burst grouping, sharpness scoring, keep-best-reject-rest, compare and
  survey views all work burst by burst.

## Features

**Culling**
- Pick / reject / clear with auto-advance, and undo (a whole burst action undoes in one step).
- Star ratings (1–5) and colour labels (6–9), written as `.xmp` next to the copies, so Lightroom,
  Bridge and Capture One see them.
- Filters by decision, ISO, lens, capture time, stars and colour label.
- Progress is saved, so reopening a folder resumes at the first undecided frame.

**Bursts**
- Frames shot within 1 s of each other (adjustable) are grouped, and two camera bodies are kept apart.
- **Burst view (B)**: the whole burst side by side.
- **Sharpness score** for every frame, measured around the camera's focus point, or on the sharpest
  part of the frame if none is recorded. Shown as a percentage of the burst's best, with ★ on the best.
- **J** jumps to the sharpest frame; **K** keeps the current frame and rejects the rest.
- **Compare (C)**: the burst's sharpest frame is pinned on the left while you step through the rest
  on the right. Zoom and pan stay in sync, and compare closes when the next burst starts.
- **Survey (V)**: 2–4 frames side by side; **Z** zooms each one to its own focus point.

**Checking focus and exposure**
- **Z** or double-click: 100 % on the focus point (Nikon Z) or at the cursor. Optional *hold Space to peek*.
- **Focus point (A)** box drawn on the photo.
- **Close-up panel (/)**: the subject at 100 % beside the full photo.
- **Focus peaking (E)**, with adjustable sensitivity and colour.
- **RAW histogram** and **clipping view (H)** measured from the sensor data, with per-channel
  clipped percentages.

**Assist (suggestions only, you decide)**
- **First pass**: after a folder opens, marks each burst's keeper (◆) and soft frames (≈).
  Optionally rejects the soft frames and moves them to the end of the filmstrip for review.
- **Last pass (Ctrl+L)**: flags softer duplicate picks, soft picks, blown highlights and undecided
  frames. Optionally moves flagged picks to the end, still picked, for you to confirm.

**Workflow**
- **Card import (Ctrl+I)**: copy a card to a working folder and a backup folder at once, renaming
  with a template, sorting into date folders and optionally checksum-verifying each copy.
- **Card cache**: when you cull straight from a card, RAWs are copied to a fast disk in the background.
- Filmstrip boxes: green = picked, red = rejected, dashed red = flagged by the last pass, amber = current.
- Every optional feature can be switched on or off in **Settings**.

## Keyboard

| Key | Action |
|---|---|
| **P** / **X** (Delete) / **U** | Pick / reject / clear |
| **Ctrl+Z** | Undo |
| **→** Space · **←** Backspace · Home / End · **N** | Navigate · next undecided |
| **B** · **K** · **J** | Burst view · keep best, reject rest · jump to sharpest |
| **C** · Shift+C · Shift+P / Shift+X | Compare · pin current · decide the pinned frame |
| **V** | Survey |
| **Z** · **F** · Ctrl+1/2/3 · wheel | 100 % ↔ fit · fit · 100/200/50 % · zoom |
| **L** | Lock zoom across frames |
| **A** · **E** · **H** · **/** | Focus point · peaking · clipping · close-up panel |
| **1–5**, **0** · **6–9** | Stars, clear · colour labels |
| Ctrl+F · Ctrl+Shift+F | Filters · clear filters |
| Ctrl+Shift+A · Ctrl+L | Apply first-pass suggestions · last pass |
| Ctrl+I · Ctrl+O · Ctrl+Shift+O · Ctrl+E | Import card · open folder · change output · open output folder |
| **R** | Render this frame from RAW data |
| I · S · F11 · F1 | Info panel · filmstrip · full screen · all shortcuts |

## Supported cameras

Every major RAW format: NEF, NRW, CR3, CR2, CRW, ARW, SR2, SRF, RAF, ORF, RW2, RWL, DNG, PEF,
SRW, IIQ, 3FR, FFF, ERF, MEF, MOS, KDC, DCR, MRW, X3F, GPR and more. Tested on real files from
the Nikon Z 8 and Z 9, Canon EOS R5 and R6, Sony A1 and A7R V, and Fujifilm X-H2S and X-T5.

Known limits:
- **Nikon High Efficiency (HE / HE★) NEFs.** LibRaw can't decode these yet, so the histogram and
  clipping view use the camera's full-size embedded JPEG instead. Everything else works.
- **Focus point.** Currently read from Nikon Z files shot with a focus area. Auto-area shots, and
  other brands, use the sharpest part of the frame instead.

## Install

- **Windows:** run `Imai-Setup-x.y.z-x64.exe` from
  [Releases](https://github.com/varunmarimuthu-alt/imai/releases/latest). You can pick any drive,
  install without admin rights, and add a right-click **Cull with Imai** option to folders.
  The installer is not code-signed, so if SmartScreen appears click **More info → Run anyway**.
- **Linux:** unpack the `.tar.gz` and run `Imai/install.sh`.
- **macOS:** use the `.dmg` when a release includes one (unsigned, so open it with right-click → Open).

## Build from source

Python 3.11–3.13.

```
pip install -r requirements.txt
python run_imai.py [folder]
```

| Platform | Command | Output |
|---|---|---|
| Windows | `MAKE_INSTALLER.bat` (installs Python and Inno Setup if needed) | `dist\installer\Imai-Setup-…exe` |
| macOS | `./build_macos.sh` | `dist/Imai-…-macOS.dmg` |
| Linux | `./build_linux.sh` | `dist/Imai-…-linux-x86_64.tar.gz` |

GitHub Actions builds all three and publishes a release (`.github/workflows/build.yml`).

**Tests**
- `tests/test_rawfile.py`, `tests/test_assist.py`: the RAW engine and assist logic.
- `tests/smoke_gui.py`: drives the real window headless through every feature.
- `tests/test_real_raw.py`: downloads CC0 samples from [raw.pixls.us](https://raw.pixls.us) and checks
  previews, metadata, focus points and RAW histograms.

**Diagnostics:** `python -m imai.rawfile FILE.NEF` prints the preview found, the timing and the metadata.

## Project layout

```
imai/rawfile.py      RAW parsing, embedded-preview extraction, EXIF / Nikon maker notes
imai/loader.py       background decoding, caches, analysis jobs
imai/analysis.py     sharpness, focus peaking, clipping, RAW histogram (LibRaw)
imai/assist.py       first-pass / last-pass logic
imai/session.py      decisions, background copier, XMP ratings
imai/importer.py     card import with backup and renaming
imai/background.py   metadata scan, burst grouping, card cache
imai/viewer.py · survey.py · widgets.py · mainwindow.py   user interface
assets/              logo (SVG), icons, installer artwork
packaging/           PyInstaller spec, Inno Setup script, Linux desktop entry
```

## Licence

Copyright © 2026 Varun Marimuthu. Built with AI assistance.

Imai is free software: you can redistribute it and/or modify it under the terms of the
**GNU General Public License v3.0** or (at your option) any later version. It comes with **no warranty**.
See [LICENSE.txt](LICENSE.txt). Third-party components and their licences are listed in
[NOTICE.txt](NOTICE.txt).
