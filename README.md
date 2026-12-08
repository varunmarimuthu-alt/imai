![Imai](assets/branding/banner.png)

# Imai — cull RAW in the blink of an eye

**Imai** (இமை, Tamil for *eyelid*) is a fast RAW culling viewer for Windows, macOS and Linux.
Point it at a card or folder, press **P** to keep a frame and **X** to reject it, and Imai
copies each file into a *Picks* or *Rejects* folder and jumps to the next frame.

Created by Varun Marimuthu. Built with AI assistance.

## Why it's fast
- **No demosaicing.** Imai pulls the camera's own embedded JPEG preview out of the RAW
  (Nikon Z bodies embed a full-resolution one), using memory-mapped reads that touch only a
  few kilobytes of file structure.
- **Screen-sized decode first.** libjpeg-turbo decodes at reduced size for the monitor,
  then the full-resolution preview loads in the background for 100 % zoom.
- **Prefetching.** The next frames (in the direction you are moving) are already decoded
  while you look at the current one.
- **Copies never block you.** Files are copied on a background thread while you keep culling.

## Safe by design
- Your **input folder is never modified.** Every write is checked to land inside the output
  folder, and the output can't be inside the input folder.
- Decisions are **copies**, never moves. Changing your mind (or **U** / **Ctrl+Z**) removes
  only Imai's own copy from the output folder.
- JPEGs in the input folder are ignored. Matching `.xmp` sidecars are copied too (this can be
  turned off in Settings).
- Progress is saved in `.imai-session.json` in the output folder. Reopen the same folder to
  resume at the first undecided frame.

## Supported RAW formats
NEF, NRW, CR3, CR2, CRW, ARW, SR2, SRF, RAF, ORF, RW2, RWL, DNG, PEF, SRW, IIQ, 3FR, FFF,
ERF, MEF, MOS, KDC, DCR, MRW, X3F, GPR and more. Files without a usable embedded preview
fall back to LibRaw (rawpy).

## Features
- **Burst view (B)** — frames shot within 1 s of each other (adjustable) are grouped; see the
  whole burst side by side. **K** keeps the current frame and rejects the other undecided
  frames in one go (one **Ctrl+Z** undoes it all).
- **Sharpness score** — every frame gets a focus score measured around the camera's focus
  point (or on the sharpest part of the frame). Shown as a percentage of the burst's best,
  with a ★ on the sharpest; **J** jumps to it.
- **Focus point (A)** — the AF area recorded by Nikon Z bodies is drawn on the photo, and
  **Z** zooms to 100 % right on it.
- **Clipping (H)** — blown highlights in red, blocked shadows in blue.
- **Compare (C)** — in a burst, the sharpest frame is pinned on the left and you step through the
  burst's other frames on the right; compare closes by itself when the next burst starts.
  On a single frame, that frame is pinned and you browse on as usual. Zoom and pan stay in sync.
  **Shift+P / Shift+X** decide the pinned frame.
- **Stars and colour labels** — 1–5 / 0 and 6–9 (red, yellow, green, blue), written as `.xmp`
  next to the copies in the output folder, so Lightroom, Bridge and Capture One see them.
- **Quick filters (Ctrl+F)** — ISO range, lens, capture-time range, minimum stars, label.
- **Close-up panel (/)** — the subject at 100 % (or 200 %) beside the full photo, centred on the
  focus point or, if none is recorded, on the sharpest part of the frame. Optional **hold Space
  to peek** at 100 %.
- **Focus peaking (E)** — in-focus edges coloured; sensitivity and colour in Settings.
- **RAW histogram** — histogram and clipping (H) measured from the RAW sensor data via LibRaw,
  with per-channel clipped percentages; or the instant embedded-JPEG version (Settings).
- **Survey (V)** — 2–4 frames side by side at the same zoom; Z zooms each to its own focus point.
- **First pass** — after opening a folder Imai measures every frame and suggests the keeper of
  each burst (◆) and the soft frames (≈). Optionally offers to reject the soft frames for you.
- **Last pass (Ctrl+L, or automatically at the end of the folder)** — flags picks that are softer
  than another pick in the same burst, soft picks, picks with blown highlights, and anything
  still undecided.
- **Card import (Ctrl+I)** — copy a card to a working folder and a backup folder at once,
  renamed with a template, into date folders, optionally checksum-verified; then start culling.
- **Auto-cull keeps you in charge** — when the first pass rejects soft frames, they move to the
  end of the filmstrip so you can scroll there and pick any back. The last pass (auto-cull mode)
  moves its flagged picks to the end *without* rejecting them, for you to keep (P) or drop (X).
- **Filmstrip borders** — green = picked, red = rejected, dashed red = flagged by the last pass,
  amber = the photo you're on.
- Every one of these can be switched on/off in **Settings**.
- **Card cache** — from a memory card, Imai first copies the RAWs to a fast local disk in the
  background (nearest frames first) and reads from there. Deleted when you open another
  folder or quit.

## Keyboard
| Key | Action |
|---|---|
| **P** / **X** (or Delete) / **U** | Pick / reject (copy, then next) / clear |
| **Ctrl+Z** | Undo |
| **→ / Space**, **← / Backspace**, **Home / End**, **N** | Navigate, next undecided |
| **B**, **K**, **J** | Burst view, keep best & reject rest, jump to sharpest |
| **C**, **Shift+C**, **Shift+P / X** | Compare on/off, pin the current frame, pick / reject the pinned frame |
| **Z** or double-click | Fit ↔ 100 % (on the focus point / at the cursor) |
| **A**, **H** | Focus point, clipping overlay |
| **F**, **Ctrl+1 / 2 / 3**, **+ / −**, wheel | Fit, 100 / 200 / 50 %, zoom |
| **L** | Lock zoom across frames |
| **1–5**, **0**, **6–9** | Stars, clear stars, colour labels |
| **Ctrl+F**, **Ctrl+Shift+F** | Filters, clear filters |
| **R** | Render from RAW (LibRaw) |
| **I / S / F11 / Esc** | Info panel / filmstrip / full screen / leave mode |
| **Ctrl+O**, **Ctrl+Shift+O**, **Ctrl+E** | Open input, change output, open output folder |

## Install (Windows)
Run `Imai-Setup-1.2.2-x64.exe`. You can choose the install folder (any drive), install for
just yourself without admin rights, add a desktop shortcut, and add **“Cull with Imai”** to the
right-click menu of folders. The installer adds a Start-menu entry and an uninstaller.

## Build it yourself
**Windows, easiest:** double-click `MAKE_INSTALLER.bat` — it installs Python and Inno Setup if needed and builds the installer.

**Windows, manual** (Python 3.11–3.13 from python.org, plus `winget install JRSoftware.InnoSetup`):
```
build_windows.bat
```
→ `dist\installer\Imai-Setup-1.2.2-x64.exe` (the app itself is in `dist\Imai\`).

**macOS:** `./build_macos.sh` → `dist/Imai-1.2.2-macOS.dmg`
**Linux:** `./build_linux.sh` → `dist/Imai-1.2.2-linux-x86_64.tar.gz` (then `Imai/install.sh`)

**All three at once:** push this folder to a GitHub repository and push a tag such as `v1.2.2`.
`.github/workflows/build.yml` builds the Windows installer, macOS DMG and Linux tarball and
attaches them to a GitHub Release. You can also start it by hand from the Actions tab.

**Run from source:** `pip install -r requirements.txt` then `python run_imai.py [folder]`.

**Diagnostics:** `python -m imai.rawfile path\to\DSC_0001.NEF` prints what preview was found,
how long extraction took, and the parsed metadata.

**Icons:** `python tools/make_icons.py` regenerates every icon from the SVG logo
(needs Pillow and `rsvg-convert`).

## Project layout
```
imai/rawfile.py     RAW container parsing, embedded-preview extraction, EXIF (pure Python)
imai/loader.py      thread-pool decoding, multi-level caches, histogram
imai/viewer.py      zoom/pan view
imai/session.py     decisions + background copier (non-destructive guards)
imai/widgets.py     info panel, histogram, filmstrip
imai/mainwindow.py  window, shortcuts, navigation
assets/             logo (SVG), PNG/ICO/ICNS icons, installer artwork
packaging/          PyInstaller spec, Inno Setup script, Linux desktop entry
```

See `LICENSE.txt` (personal, non-commercial use) and `NOTICE.txt` (third-party credits).
